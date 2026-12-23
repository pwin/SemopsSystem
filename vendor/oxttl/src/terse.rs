//! Shared parser implementation for Turtle and TriG.

use crate::lexer::{N3Lexer, N3LexerMode, N3LexerOptions, N3Token, resolve_local_name};
use crate::toolkit::{Lexer, Parser, RuleRecognizer, RuleRecognizerError, TokenOrLineJump};
use crate::{MAX_BUFFER_SIZE, MIN_BUFFER_SIZE};
use oxiri::Iri;
#[cfg(feature = "rdf-12")]
use oxrdf::Triple;
use oxrdf::vocab::{rdf, xsd};
use oxrdf::{BlankNode, GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
use std::collections::HashMap;
use std::collections::hash_map::Iter;

// SemOps System: four flags, each a separate fact about where recovery stands.
#[expect(clippy::struct_excessive_bools)]
pub struct TriGRecognizer {
    stack: Vec<TriGState>,
    cur_subject: Vec<NamedOrBlankNode>,
    cur_predicate: Vec<NamedNode>,
    cur_object: Vec<Term>,
    cur_graph: GraphName,
    #[cfg(feature = "rdf-12")]
    cur_reifier: Vec<NamedOrBlankNode>,
    lenient: bool,
    /// Added in SemOps System: whether the statement an error was found in was inside a
    /// TriG graph block, so that recovery resumes inside that block, in its graph.
    recovering_in_graph: bool,
    /// Added in SemOps System: whether the last thing read was a lexer error, so that a line
    /// jump straight after it can end the statement the error was in.
    after_lexer_error: bool,
    /// Added in SemOps System: whether a line jump came between the last token and this one.
    /// A SPARQL-style directive (`PREFIX`, `BASE`, `VERSION`) has no closing `.`, so where one
    /// is left incomplete, a token on the next line starts the next statement.
    line_jumped: bool,
    /// Added in SemOps System: whether the last error was inside a SPARQL-style directive, so
    /// that recovery ends at its line rather than at the next `.`, which a directive of that
    /// form does not have.
    after_directive_error: bool,
}

#[expect(clippy::partial_pub_fields)]
pub struct TriGRecognizerContext {
    pub lexer_options: N3LexerOptions,
    pub with_graph_name: bool,
    prefixes: HashMap<String, Iri<String>>,
}

impl TriGRecognizerContext {
    pub fn prefixes(&self) -> Iter<'_, String, Iri<String>> {
        self.prefixes.iter()
    }
}

impl RuleRecognizer for TriGRecognizer {
    type TokenRecognizer = N3Lexer;
    type Output = Quad;
    type Context = TriGRecognizerContext;

    fn error_recovery_state(mut self) -> Self {
        self.forget_statement();
        self.after_lexer_error = true;
        self
    }

    // Added in SemOps System: upstream's body is `recognize_token`, below. A rule that
    // fails on the `.` or `}` ending its statement has consumed that token, and upstream
    // then skipped to the next one, losing the statement after the error; here recovery
    // resumes straight after it. Errors that leave the stack in place, and a rule that
    // hands the token on to recovery itself, are left as they were.
    //
    // A lexer error whose bad token ran to the end of its line (a short string left open)
    // has taken the statement's `.` with it, so a line jump straight after a lexer error
    // ends the statement there. After any other lexer error a token comes first, and
    // recovery skips to the next `.` as before.
    fn recognize_next(
        mut self,
        token: TokenOrLineJump<N3Token<'_>>,
        context: &mut TriGRecognizerContext,
        results: &mut Vec<Quad>,
        errors: &mut Vec<RuleRecognizerError>,
    ) -> Self {
        let after_lexer_error = std::mem::take(&mut self.after_lexer_error);
        if matches!(token, TokenOrLineJump::LineJump) {
            // An error in a SPARQL-style directive, which ends at its line rather than at a
            // `.`, is recovered from at the line's end, as a lexer error that ran to it is.
            if self.stack.is_empty()
                && (after_lexer_error || std::mem::take(&mut self.after_directive_error))
            {
                self.resume_after(".");
                return self;
            }
            self.line_jumped = true;
            return self;
        }
        let ends = match &token {
            TokenOrLineJump::Token(N3Token::Punctuation(p @ ("." | "}"))) => Some(*p),
            _ => None,
        };
        let before = errors.len();
        let mut next = self.recognize_token(token, context, results, errors);
        next.line_jumped = false;
        if let Some(punctuation) = ends {
            if errors.len() > before && next.stack.is_empty() {
                next.resume_after(punctuation);
            }
        }
        next
    }

    fn recognize_end(
        mut self,
        _context: &mut TriGRecognizerContext,
        results: &mut Vec<Self::Output>,
        errors: &mut Vec<RuleRecognizerError>,
    ) {
        // SemOps System: a document may end straight after a SPARQL-style directive, whose
        // end marker is then still on the stack.
        if matches!(
            self.stack.last(),
            Some(TriGState::SparqlDirectiveEnd { .. })
        ) {
            self.stack.pop();
        }
        match &*self.stack {
            [] | [TriGState::TriGDoc] => {
                debug_assert!(
                    self.cur_subject.is_empty(),
                    "The cur_subject stack must be empty if the state stack is empty"
                );
                debug_assert!(
                    self.cur_predicate.is_empty(),
                    "The cur_predicate stack must be empty if the state stack is empty"
                );
                debug_assert!(
                    self.cur_object.is_empty(),
                    "The cur_object stack must be empty if the state stack is empty"
                );
            }
            [.., TriGState::LiteralPossibleSuffix { value, emit: true }] => {
                self.cur_object
                    .push(Literal::new_simple_literal(value).into());
                self.emit_quad(results);
                errors.push("Triples should be followed by a dot".into())
            }
            _ => errors.push("Unexpected end".into()), // TODO
        }
    }

    fn lexer_options(context: &TriGRecognizerContext) -> &N3LexerOptions {
        &context.lexer_options
    }
}

impl TriGRecognizer {
    fn recognize_token(
        mut self,
        token: TokenOrLineJump<N3Token<'_>>,
        context: &mut TriGRecognizerContext,
        results: &mut Vec<Quad>,
        errors: &mut Vec<RuleRecognizerError>,
    ) -> Self {
        let TokenOrLineJump::Token(token) = token else {
            return self;
        };
        if let Some(rule) = self.stack.pop() {
            match rule {
                // [1] 	trigDoc 	::= 	(directive | block)*
                // [2] 	block 	::= 	triplesOrGraph | wrappedGraph | triples2 | ("GRAPH" labelOrSubject wrappedGraph)
                // [8] 	directive 	::= 	prefixID | base | version | sparqlPrefix | sparqlBase | sparqlVersion
                // [9] 	prefixID 	::= 	'@prefix' PNAME_NS IRIREF '.'
                // [10] base 	::= 	'@base' IRIREF '.'
                // [11] version 	::= 	'@version' VersionSpecifier '.'
                // [12] sparqlPrefix 	::= 	"PREFIX" PNAME_NS IRIREF
                // [13] sparqlBase 	::= 	"BASE" IRIREF
                // [14] sparqlVersion 	::= 	"VERSION" VersionSpecifier
                TriGState::TriGDoc => {
                    self.cur_graph = GraphName::DefaultGraph;
                    self.stack.push(TriGState::TriGDoc);
                    match token {
                        // SemOps System: a SPARQL-style directive is followed by
                        // `SparqlDirectiveEnd`, which says what a `.` after it is.
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("base") => {
                            self.stack
                                .push(TriGState::SparqlDirectiveEnd { keyword: "BASE" });
                            self.stack.push(TriGState::BaseExpectIri);
                            self
                        }
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("prefix") => {
                            self.stack
                                .push(TriGState::SparqlDirectiveEnd { keyword: "PREFIX" });
                            self.stack.push(TriGState::PrefixExpectPrefix);
                            self
                        }
                        #[cfg(feature = "rdf-12")]
                        N3Token::PlainKeyword(k) if k.eq_ignore_ascii_case("version") => {
                            self.stack
                                .push(TriGState::SparqlDirectiveEnd { keyword: "VERSION" });
                            self.stack.push(TriGState::VersionExpectVersion);
                            self
                        }
                        N3Token::LangTag {
                            language: "prefix",
                            #[cfg(feature = "rdf-12")]
                                direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::PrefixExpectPrefix);
                            self
                        }
                        N3Token::LangTag {
                            language: "base",
                            #[cfg(feature = "rdf-12")]
                                direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::BaseExpectIri);
                            self
                        }
                        #[cfg(feature = "rdf-12")]
                        N3Token::LangTag {
                            language: "version",
                            direction: None,
                        } => {
                            self.stack.push(TriGState::ExpectDot);
                            self.stack.push(TriGState::VersionExpectVersion);
                            self
                        }
                        N3Token::PlainKeyword(k)
                            if k.eq_ignore_ascii_case("graph") && context.with_graph_name =>
                        {
                            self.stack.push(TriGState::WrappedGraph);
                            self.stack.push(TriGState::GraphName);
                            self
                        }
                        N3Token::Punctuation("{") if context.with_graph_name => {
                            self.stack.push(TriGState::WrappedGraph);
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                        _ => {
                            self.stack.push(TriGState::TriplesOrGraph);
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                    }
                }
                TriGState::ExpectDot => {
                    self.cur_subject.pop();
                    if token == N3Token::Punctuation(".") {
                        self
                    } else {
                        errors.push("A dot is expected at the end of statements".into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // SemOps System: a `.` straight after a SPARQL-style directive is the
                // commonest slip there, since most documents start with `@prefix ... .` lines.
                // It is reported as what it is, and consumed, so the next statement is read.
                TriGState::SparqlDirectiveEnd { keyword } => {
                    if token == N3Token::Punctuation(".") {
                        let example = match keyword {
                            "BASE" => "@base <...> .",
                            "PREFIX" => "@prefix ex: <...> .",
                            _ => "@version \"1.2\" .",
                        };
                        errors.push(
                            format!(
                                "{keyword} takes no closing dot; {example} is the form that has one"
                            )
                            .into(),
                        );
                        self
                    } else {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::BaseExpectIri => {
                    if let N3Token::IriRef(iri) = token {
                        context.lexer_options.base_iri = Some(Iri::parse_unchecked(iri));
                        self
                    } else {
                        self.directive_error(
                            token,
                            context,
                            results,
                            errors,
                            "The BASE keyword should be followed by an IRI",
                        )
                    }
                }
                TriGState::PrefixExpectPrefix => match token {
                    N3Token::PrefixedName { prefix, local, .. } if local.is_empty() => {
                        self.stack.push(TriGState::PrefixExpectIri {
                            name: prefix.to_owned(),
                        });
                        self
                    }
                    _ => self.directive_error(
                        token,
                        context,
                        results,
                        errors,
                        "The PREFIX keyword should be followed by a prefix like 'ex:'",
                    ),
                },
                TriGState::PrefixExpectIri { name } => {
                    if let N3Token::IriRef(iri) = token {
                        context.prefixes.insert(name, Iri::parse_unchecked(iri));
                        self
                    } else {
                        self.directive_error(token, context, results, errors, "The PREFIX declaration should be followed by a prefix and its value as an IRI")
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::VersionExpectVersion => {
                    if let N3Token::String(_) = token {
                        self
                    } else {
                        self.directive_error(token, context, results, errors, "The VERSION keyword should be followed by a single quoted string like \"1.2\"")
                    }
                }
                // [3] 	triplesOrGraph 	::= 	(labelOrSubject (wrappedGraph | (predicateObjectList '.'))) | (reifiedTriple predicateObjectList? '.')
                // [4] 	triples2 	::= 	(blankNodePropertyList predicateObjectList? '.') | (collection predicateObjectList '.')'
                TriGState::TriplesOrGraph => match token {
                    N3Token::IriRef(iri) => {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: NamedNode::new_unchecked(iri).into(),
                            });
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.stack
                                .push(TriGState::WrappedGraphOrPredicateObjectList {
                                    term: t.into(),
                                });
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: BlankNode::new_unchecked(label).into(),
                            });
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack
                            .push(TriGState::WrappedGraphBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.stack.push(TriGState::SubjectCollectionBeginning);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::MaybePredicateObjectList);
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid subject or graph name"),
                },
                TriGState::WrappedGraphOrPredicateObjectList { term } => {
                    if token == N3Token::Punctuation("{") && context.with_graph_name {
                        self.cur_graph = term.into();
                        self.stack.push(TriGState::WrappedGraph);
                    } else {
                        self.cur_subject.push(term);
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::PredicateObjectList);
                    }
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::WrappedGraphBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.stack
                            .push(TriGState::WrappedGraphOrPredicateObjectList {
                                term: BlankNode::default().into(),
                            });
                        self
                    } else {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::ExpectDot);
                        self.stack.push(TriGState::SubjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectBlankNodePropertyListEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.stack
                            .push(TriGState::SubjectBlankNodePropertyListAfter);
                        self
                    } else {
                        errors.push("blank node property lists should end with a ']'".into());
                        self.stack
                            .push(TriGState::SubjectBlankNodePropertyListAfter);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectBlankNodePropertyListAfter => {
                    if matches!(token, N3Token::Punctuation("." | "}")) {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    } else {
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectCollectionBeginning => {
                    if let N3Token::Punctuation(")") = token {
                        self.cur_subject.push(rdf::NIL.into());
                        self
                    } else {
                        let root = BlankNode::default();
                        self.cur_subject.push(root.clone().into());
                        self.cur_subject.push(root.into());
                        self.cur_predicate.push(rdf::FIRST.into());
                        self.stack.push(TriGState::SubjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::SubjectCollectionPossibleEnd => {
                    let old = self.cur_subject.pop().unwrap();
                    self.cur_object.pop();
                    if let N3Token::Punctuation(")") = token {
                        self.cur_predicate.pop();
                        results.push(Quad::new(old, rdf::REST, rdf::NIL, self.cur_graph.clone()));
                        self
                    } else {
                        let new = BlankNode::default();
                        results.push(Quad::new(
                            old,
                            rdf::REST,
                            new.clone(),
                            self.cur_graph.clone(),
                        ));
                        self.cur_subject.push(new.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [5]  wrappedGraph  ::=  '{' triplesBlock? '}'
                // [6]  triplesBlock  ::=  triples ('.' triplesBlock?)?
                TriGState::WrappedGraph => {
                    if token == N3Token::Punctuation("{") {
                        self.stack.push(TriGState::WrappedGraphPossibleEnd);
                        self.stack.push(TriGState::Triples);
                        self
                    } else {
                        self.error(errors, "The GRAPH keyword should be followed by a graph name and a value in '{'")
                    }
                }
                TriGState::WrappedGraphPossibleEnd => {
                    self.cur_subject.pop();
                    match token {
                        N3Token::Punctuation("}") => self,
                        N3Token::Punctuation(".") => {
                            self.stack.push(TriGState::WrappedGraphPossibleEnd);
                            self.stack.push(TriGState::Triples);
                            self
                        }
                        _ => {
                            errors.push(
                                "A '}' or a '.' is expected at the end of a graph block".into(),
                            );
                            self.recognize_next(
                                TokenOrLineJump::Token(token),
                                context,
                                results,
                                errors,
                            )
                        }
                    }
                }
                // [16] triples 	::= 	(subject predicateObjectList) | (blankNodePropertyList predicateObjectList?) | (reifiedTriple predicateObjectList?)
                // [20] 	subject 	::= 	iri | BlankNode | collection
                TriGState::Triples => match token {
                    N3Token::Punctuation("}") => {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                        // Early end
                    }
                    N3Token::Punctuation("[") => {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack
                            .push(TriGState::TriplesBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_subject.push(NamedNode::new_unchecked(iri).into());
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_subject.push(t.into());
                            self.stack.push(TriGState::PredicateObjectList);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_subject
                            .push(BlankNode::new_unchecked(label).into());
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::PredicateObjectList);
                        self.stack.push(TriGState::SubjectCollectionBeginning);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack.push(TriGState::MaybePredicateObjectList);
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF subject"),
                },
                TriGState::TriplesBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    } else {
                        self.stack.push(TriGState::SubjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [7]  labelOrSubject  ::=  iri | BlankNode
                TriGState::GraphName => match token {
                    N3Token::IriRef(iri) => {
                        self.cur_graph = NamedNode::new_unchecked(iri).into();
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_graph = t.into();
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_graph = BlankNode::new_unchecked(label).into();
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack.push(TriGState::GraphNameAnonEnd);
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid graph name"),
                },
                TriGState::GraphNameAnonEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_graph = BlankNode::default().into();
                        self
                    } else {
                        self.error(errors, "Anonymous blank node with a property list are not allowed as graph name")
                    }
                }
                // [17] 	predicateObjectList 	::= 	verb objectList (';' (verb objectList)?)*
                #[cfg(feature = "rdf-12")]
                TriGState::MaybePredicateObjectList => {
                    if token != N3Token::Punctuation(".") {
                        self.stack.push(TriGState::PredicateObjectList);
                    }
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::PredicateObjectList => {
                    self.stack.push(TriGState::PredicateObjectListEnd);
                    self.stack.push(TriGState::ObjectsList);
                    self.stack.push(TriGState::Verb);
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::PredicateObjectListEnd => {
                    self.cur_predicate.pop();
                    if token == N3Token::Punctuation(";") {
                        self.stack
                            .push(TriGState::PredicateObjectListPossibleContinuation);
                        self
                    } else {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::PredicateObjectListPossibleContinuation => {
                    if token == N3Token::Punctuation(";") {
                        self.stack
                            .push(TriGState::PredicateObjectListPossibleContinuation);
                        self
                    } else if matches!(token, N3Token::Punctuation("." | "}" | "]" | "|}")) {
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    } else {
                        self.stack.push(TriGState::PredicateObjectListEnd);
                        self.stack.push(TriGState::ObjectsList);
                        self.stack.push(TriGState::Verb);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [18] 	objectList 	::= 	object annotation (',' object annotation)*
                // [40] 	annotation 	::= 	(reifier | annotationBlock)*
                // [41] 	annotationBlock 	::= 	'{|' predicateObjectList '|}'
                TriGState::ObjectsList => {
                    self.stack.push(TriGState::AnnotationBlock {
                        #[cfg(feature = "rdf-12")]
                        with_reifier: false,
                    });
                    self.stack.push(TriGState::Object);
                    self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                }
                TriGState::AnnotationBlock {
                    #[cfg(feature = "rdf-12")]
                    with_reifier,
                } => match token {
                    N3Token::Punctuation(",") => {
                        self.cur_object.pop();
                        #[cfg(feature = "rdf-12")]
                        if with_reifier {
                            self.cur_reifier.pop();
                        }
                        self.stack.push(TriGState::AnnotationBlock {
                            #[cfg(feature = "rdf-12")]
                            with_reifier: false,
                        });
                        self.stack.push(TriGState::Object);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("~") => {
                        self.stack
                            .push(TriGState::AnnotationBlock { with_reifier: true });
                        self.stack.push(TriGState::Reifier {
                            triple: Triple::new(
                                self.cur_subject.last().unwrap().clone(),
                                self.cur_predicate.last().unwrap().clone(),
                                self.cur_object.last().unwrap().clone(),
                            ),
                        });
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("{|") => {
                        let reifier = if with_reifier {
                            self.cur_reifier.last().unwrap().clone()
                        } else {
                            let reifier = BlankNode::default();
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                Triple::new(
                                    self.cur_subject.last().unwrap().clone(),
                                    self.cur_predicate.last().unwrap().clone(),
                                    self.cur_object.last().unwrap().clone(),
                                ),
                                self.cur_graph.clone(),
                            ));
                            reifier.into()
                        };
                        self.cur_subject.push(reifier);
                        self.stack.push(TriGState::AnnotationEnd { with_reifier });
                        self.stack.push(TriGState::PredicateObjectList);
                        self
                    }
                    _ => {
                        self.cur_object.pop();
                        #[cfg(feature = "rdf-12")]
                        if with_reifier {
                            self.cur_reifier.pop();
                        }
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                #[cfg(feature = "rdf-12")]
                TriGState::AnnotationEnd { with_reifier } => {
                    self.cur_subject.pop();
                    self.stack.push(TriGState::AnnotationBlock { with_reifier });
                    if token == N3Token::Punctuation("|}") {
                        self
                    } else {
                        self.error(errors, "Annotations should end with '|}'")
                            .recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                // [19] 	verb 	::= 	predicate | 'a'
                // [21] 	predicate 	::= 	iri
                TriGState::Verb => match token {
                    N3Token::PlainKeyword("a") => {
                        self.cur_predicate.push(rdf::TYPE.into());
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_predicate.push(NamedNode::new_unchecked(iri));
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_predicate.push(t);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    _ => self.error(errors, "TOKEN is not a valid predicate"),
                },
                // [22] object 	::= 	iri | BlankNode | collection | blankNodePropertyList | literal | tripleTerm | reifiedTriple
                // [23] literal 	::= 	RDFLiteral | NumericLiteral | BooleanLiteral
                // [24] blankNodePropertyList 	::= 	'[' predicateObjectList ']'
                // [25] collection 	::= 	'(' object* ')'
                // [26] NumericLiteral 	::= 	INTEGER | DECIMAL | DOUBLE
                // [27] RDFLiteral 	::= 	String (LANG_DIR | ('^^' iri))?
                // [28] BooleanLiteral 	::= 	'true' | 'false'
                // [29] String 	::= 	STRING_LITERAL_QUOTE | STRING_LITERAL_SINGLE_QUOTE | STRING_LITERAL_LONG_SINGLE_QUOTE | STRING_LITERAL_LONG_QUOTE
                // [30] iri 	::= 	IRIREF | PrefixedName
                // [31] PrefixedName 	::= 	PNAME_LN | PNAME_NS
                // [32] BlankNode 	::= 	BLANK_NODE_LABEL | ANON
                TriGState::Object => match token {
                    N3Token::IriRef(iri) => {
                        self.cur_object.push(NamedNode::new_unchecked(iri).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_object.push(t.into());
                            self.emit_quad(results);
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_object.push(BlankNode::new_unchecked(label).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Punctuation("[") => {
                        self.stack
                            .push(TriGState::ObjectBlankNodePropertyListCurrent);
                        self
                    }
                    N3Token::Punctuation("(") => {
                        self.stack.push(TriGState::ObjectCollectionBeginning);
                        self
                    }
                    N3Token::String(value) | N3Token::LongString(value) => {
                        self.stack
                            .push(TriGState::LiteralPossibleSuffix { value, emit: true });
                        self
                    }
                    N3Token::Integer(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::INTEGER).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Decimal(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::DECIMAL).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::Double(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::DOUBLE).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PlainKeyword("true") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("true", xsd::BOOLEAN).into());
                        self.emit_quad(results);
                        self
                    }
                    N3Token::PlainKeyword("false") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("false", xsd::BOOLEAN).into());
                        self.emit_quad(results);
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<") => {
                        self.stack
                            .push(TriGState::ObjectReifiedTripleEnd { emit: true });
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    #[cfg(feature = "rdf-12")]
                    N3Token::Punctuation("<<(") => {
                        self.stack.push(TriGState::TripleTermEnd { emit: true });
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: false });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: false });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF object"),
                },
                TriGState::ObjectBlankNodePropertyListCurrent => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_object.push(BlankNode::default().into());
                        self.emit_quad(results);
                        self
                    } else {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::ObjectBlankNodePropertyListEnd);
                        self.stack.push(TriGState::PredicateObjectList);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::ObjectBlankNodePropertyListEnd => {
                    if token == N3Token::Punctuation("]") {
                        self.cur_object.push(self.cur_subject.pop().unwrap().into());
                        self.emit_quad(results);
                        self
                    } else {
                        self.error(errors, "blank node property lists should end with a ']'")
                    }
                }
                TriGState::ObjectCollectionBeginning => {
                    if let N3Token::Punctuation(")") = token {
                        self.cur_object.push(rdf::NIL.into());
                        self.emit_quad(results);
                        self
                    } else {
                        let root = BlankNode::default();
                        self.cur_object.push(root.clone().into());
                        self.emit_quad(results);
                        self.cur_subject.push(root.into());
                        self.cur_predicate.push(rdf::FIRST.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::ObjectCollectionPossibleEnd => {
                    let old = self.cur_subject.pop().unwrap();
                    self.cur_object.pop();
                    if let N3Token::Punctuation(")") = token {
                        self.cur_predicate.pop();
                        results.push(Quad::new(old, rdf::REST, rdf::NIL, self.cur_graph.clone()));
                        self
                    } else {
                        let new = BlankNode::default();
                        results.push(Quad::new(
                            old,
                            rdf::REST,
                            new.clone(),
                            self.cur_graph.clone(),
                        ));
                        self.cur_subject.push(new.into());
                        self.stack.push(TriGState::ObjectCollectionPossibleEnd);
                        self.stack.push(TriGState::Object);
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                TriGState::LiteralPossibleSuffix { value, emit } => match token {
                    #[cfg(feature = "rdf-12")]
                    N3Token::LangTag {
                        language,
                        direction,
                    } => {
                        self.cur_object.push(
                            if let Some(direction) = direction {
                                Literal::new_directional_language_tagged_literal_unchecked(
                                    value,
                                    language.to_ascii_lowercase(),
                                    direction,
                                )
                            } else {
                                Literal::new_language_tagged_literal_unchecked(
                                    value,
                                    language.to_ascii_lowercase(),
                                )
                            }
                            .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    #[cfg(not(feature = "rdf-12"))]
                    N3Token::LangTag { language } => {
                        self.cur_object.push(
                            Literal::new_language_tagged_literal_unchecked(
                                value,
                                language.to_ascii_lowercase(),
                            )
                            .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    N3Token::Punctuation("^^") => {
                        self.stack
                            .push(TriGState::LiteralExpectDatatype { value, emit });
                        self
                    }
                    _ => {
                        self.cur_object
                            .push(Literal::new_simple_literal(value).into());
                        if emit {
                            self.emit_quad(results);
                        }
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                TriGState::LiteralExpectDatatype { value, emit } => match token {
                    N3Token::IriRef(datatype) => {
                        if !self.lenient && datatype == rdf::LANG_STRING.as_str() {
                            errors.push("The datatype of a literal without a language tag must not be rdf:langString".into());
                        }
                        #[cfg(feature = "rdf-12")]
                        if !self.lenient && datatype == rdf::DIR_LANG_STRING.as_str() {
                            errors.push("The datatype of a literal without a base direction must not be rdf:dirLangString".into());
                        }
                        self.cur_object.push(
                            Literal::new_typed_literal(value, NamedNode::new_unchecked(datatype))
                                .into(),
                        );
                        if emit {
                            self.emit_quad(results);
                        }
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            if !self.lenient && t == rdf::LANG_STRING {
                                errors.push("The datatype of a literal without a language tag must not be rdf:langString".into());
                            }
                            #[cfg(feature = "rdf-12")]
                            if !self.lenient && t == rdf::DIR_LANG_STRING {
                                errors.push("The datatype of a literal without a base direction must not be rdf:dirLangString".into());
                            }
                            self.cur_object
                                .push(Literal::new_typed_literal(value, t).into());
                            if emit {
                                self.emit_quad(results);
                            }
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    _ => self
                        .error(errors, "Expecting a datatype IRI after ^^, found TOKEN")
                        .recognize_next(TokenOrLineJump::Token(token), context, results, errors),
                },
                // [29] reifiedTriple 	::= 	'<<' rtSubject verb rtObject reifier? '>>'
                #[cfg(feature = "rdf-12")]
                TriGState::SubjectReifiedTripleEnd => {
                    self.cur_subject.push(self.cur_reifier.pop().unwrap());
                    if token == N3Token::Punctuation(">>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting '>>' to close a reified triple, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::ObjectReifiedTripleEnd { emit } => {
                    self.cur_object.push(self.cur_reifier.pop().unwrap().into());
                    if emit {
                        self.emit_quad(results);
                    }
                    if token == N3Token::Punctuation(">>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting '>>' to close a reified triple, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::TripleTermEnd { emit } => {
                    let triple = Triple::new(
                        self.cur_subject.pop().unwrap(),
                        self.cur_predicate.pop().unwrap(),
                        self.cur_object.pop().unwrap(),
                    );
                    self.cur_object.push(triple.into());
                    if emit {
                        self.emit_quad(results);
                    }
                    if token == N3Token::Punctuation(")>>") {
                        self
                    } else {
                        self.error(
                            errors,
                            "Expecting ')>>' to close a triple term, found TOKEN",
                        )
                        .recognize_next(
                            TokenOrLineJump::Token(token),
                            context,
                            results,
                            errors,
                        )
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::EndOfReifiedTripleBeforeReifier => {
                    let triple = Triple::new(
                        self.cur_subject.pop().unwrap(),
                        self.cur_predicate.pop().unwrap(),
                        self.cur_object.pop().unwrap(),
                    );
                    if token == N3Token::Punctuation("~") {
                        self.stack.push(TriGState::Reifier { triple });
                        self
                    } else {
                        let reifier = BlankNode::default();
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                }
                #[cfg(feature = "rdf-12")]
                TriGState::Reifier { triple } => match token {
                    N3Token::IriRef(iri) => {
                        let reifier = NamedNode::new_unchecked(iri);
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(reifier) => {
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                triple,
                                self.cur_graph.clone(),
                            ));
                            self.cur_reifier.push(reifier.into());
                            self
                        }
                        Err(e) => {
                            let reifier = BlankNode::default();
                            results.push(Quad::new(
                                reifier.clone(),
                                rdf::REIFIES,
                                triple,
                                self.cur_graph.clone(),
                            ));
                            self.cur_reifier.push(reifier.into());
                            self.error(errors, e)
                        }
                    },
                    N3Token::BlankNodeLabel(bnode) => {
                        let reifier = BlankNode::new_unchecked(bnode);
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self
                    }
                    _ => {
                        let reifier = BlankNode::default();
                        results.push(Quad::new(
                            reifier.clone(),
                            rdf::REIFIES,
                            triple,
                            self.cur_graph.clone(),
                        ));
                        self.cur_reifier.push(reifier.into());
                        self.recognize_next(TokenOrLineJump::Token(token), context, results, errors)
                    }
                },
                // [30] 	rtSubject 	::= 	iri | BlankNode | reifiedTriple
                // [33] 	ttSubject 	::= 	iri | BlankNode
                #[cfg(feature = "rdf-12")]
                TriGState::ReifiedTripleSubject { is_reified } => match token {
                    N3Token::Punctuation("[") => {
                        self.cur_subject.push(BlankNode::default().into());
                        self.stack.push(TriGState::QuotedAnonEnd);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_subject.push(NamedNode::new_unchecked(iri).into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_subject.push(t.into());
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_subject
                            .push(BlankNode::new_unchecked(label).into());
                        self
                    }
                    N3Token::Punctuation("<<") if is_reified => {
                        self.stack.push(TriGState::SubjectReifiedTripleEnd);
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(
                        errors,
                        "TOKEN is not a valid RDF quoted triple subject: TOKEN",
                    ),
                },
                // [31] 	rtObject 	::= 	iri | BlankNode | literal | tripleTerm | reifiedTriple
                // [34] 	ttObject 	::= 	iri | BlankNode | literal | tripleTerm
                #[cfg(feature = "rdf-12")]
                TriGState::ReifiedTripleObject { is_reified } => match token {
                    N3Token::Punctuation("[") => {
                        self.cur_object.push(BlankNode::default().into());
                        self.stack.push(TriGState::QuotedAnonEnd);
                        self
                    }
                    N3Token::IriRef(iri) => {
                        self.cur_object.push(NamedNode::new_unchecked(iri).into());
                        self
                    }
                    N3Token::PrefixedName {
                        prefix,
                        local,
                        might_be_invalid_iri,
                    } => match resolve_local_name(
                        prefix,
                        &local,
                        might_be_invalid_iri,
                        &context.prefixes,
                    ) {
                        Ok(t) => {
                            self.cur_object.push(t.into());
                            self
                        }
                        Err(e) => self.error(errors, e),
                    },
                    N3Token::BlankNodeLabel(label) => {
                        self.cur_object.push(BlankNode::new_unchecked(label).into());
                        self
                    }
                    N3Token::String(value) => {
                        self.stack
                            .push(TriGState::LiteralPossibleSuffix { value, emit: false });
                        self
                    }
                    N3Token::Integer(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::INTEGER).into());
                        self
                    }
                    N3Token::Decimal(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::DECIMAL).into());
                        self
                    }
                    N3Token::Double(v) => {
                        self.cur_object
                            .push(Literal::new_typed_literal(v, xsd::DOUBLE).into());
                        self
                    }
                    N3Token::PlainKeyword("true") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("true", xsd::BOOLEAN).into());
                        self
                    }
                    N3Token::PlainKeyword("false") => {
                        self.cur_object
                            .push(Literal::new_typed_literal("false", xsd::BOOLEAN).into());
                        self
                    }
                    N3Token::Punctuation("<<(") => {
                        self.stack.push(TriGState::TripleTermEnd { emit: false });
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: false });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: false });
                        self
                    }
                    N3Token::Punctuation("<<") if is_reified => {
                        self.stack
                            .push(TriGState::ObjectReifiedTripleEnd { emit: false });
                        self.stack.push(TriGState::EndOfReifiedTripleBeforeReifier);
                        self.stack
                            .push(TriGState::ReifiedTripleObject { is_reified: true });
                        self.stack.push(TriGState::Verb);
                        self.stack
                            .push(TriGState::ReifiedTripleSubject { is_reified: true });
                        self
                    }
                    _ => self.error(errors, "TOKEN is not a valid RDF quoted triple object"),
                },
                #[cfg(feature = "rdf-12")]
                TriGState::QuotedAnonEnd => {
                    if token == N3Token::Punctuation("]") {
                        self
                    } else {
                        self.error(errors, "Anonymous blank node with a property list are not allowed in quoted triples")
                    }
                }
            }
        } else if let N3Token::Punctuation(punctuation @ ("." | "}")) = token {
            // Changed in SemOps System from upstream's
            // `// TODO: be smarter depending if we are in '{' or not`: see `resume_after`.
            self.resume_after(punctuation);
            self
        } else {
            self
        }
    }

    pub fn new_parser<B>(
        data: B,
        is_ending: bool,
        with_graph_name: bool,
        lenient: bool,
        base_iri: Option<Iri<String>>,
        prefixes: HashMap<String, Iri<String>>,
    ) -> Parser<B, Self> {
        Parser::new(
            Lexer::new(
                N3Lexer::new(N3LexerMode::Turtle, lenient),
                data,
                is_ending,
                MIN_BUFFER_SIZE,
                MAX_BUFFER_SIZE,
                Some(b"#"),
            ),
            Self {
                stack: vec![TriGState::TriGDoc],
                cur_subject: Vec::new(),
                cur_predicate: Vec::new(),
                cur_object: Vec::new(),
                cur_graph: GraphName::DefaultGraph,
                #[cfg(feature = "rdf-12")]
                cur_reifier: Vec::new(),
                lenient,
                recovering_in_graph: false,
                after_lexer_error: false,
                line_jumped: false,
                after_directive_error: false,
            },
            TriGRecognizerContext {
                with_graph_name,
                prefixes,
                lexer_options: N3LexerOptions { base_iri },
            },
        )
    }

    #[must_use]
    fn error(
        mut self,
        errors: &mut Vec<RuleRecognizerError>,
        msg: impl Into<RuleRecognizerError>,
    ) -> Self {
        errors.push(msg.into());
        self.forget_statement();
        self
    }

    /// Added in SemOps System: an error in a directive's terms. A SPARQL-style directive
    /// (`PREFIX`, `BASE`, `VERSION`) has no closing `.`, so skipping to the next `.` lost the
    /// statement after it: a `VERSION 1.2` took the `@prefix` line below it, and the parser
    /// reported its prefix undeclared. Recovery ends at the directive's line instead; and when
    /// the token that failed is on a line of its own, the directive was left incomplete at the
    /// end of its line, and the token starts the next statement, as it is read again.
    fn directive_error(
        self,
        token: N3Token<'_>,
        context: &mut TriGRecognizerContext,
        results: &mut Vec<Quad>,
        errors: &mut Vec<RuleRecognizerError>,
        msg: impl Into<RuleRecognizerError>,
    ) -> Self {
        let sparql_style = matches!(
            self.stack.last(),
            Some(TriGState::SparqlDirectiveEnd { .. })
        );
        let on_a_new_line = self.line_jumped;
        let mut next = self.error(errors, msg);
        if sparql_style {
            if on_a_new_line {
                next.line_jumped = false;
                next.resume_after(".");
                return next.recognize_next(
                    TokenOrLineJump::Token(token),
                    context,
                    results,
                    errors,
                );
            }
            next.after_directive_error = true;
        }
        next
    }

    /// Added in SemOps System, for both kinds of error: forgets the statement the error was
    /// found in, but notes whether it was inside a graph block. Upstream forgot the graph
    /// too, and read the statements after the error into the default graph.
    fn forget_statement(&mut self) {
        self.recovering_in_graph |= self
            .stack
            .iter()
            .any(|state| matches!(state, TriGState::WrappedGraphPossibleEnd));
        self.stack.clear();
        self.cur_subject.clear();
        self.cur_predicate.clear();
        self.cur_object.clear();
        #[cfg(feature = "rdf-12")]
        self.cur_reifier.clear();
        if !self.recovering_in_graph {
            self.cur_graph = GraphName::DefaultGraph;
        }
    }

    /// Added in SemOps System: picks up after the `.` or `}` ending the statement an error
    /// was found in. After a `.` inside a graph block, that is the block's next statement,
    /// in the same graph; after the `}` closing the block, or outside one, the next block.
    fn resume_after(&mut self, punctuation: &str) {
        self.after_directive_error = false;
        self.stack.push(TriGState::TriGDoc);
        if std::mem::take(&mut self.recovering_in_graph) {
            if punctuation == "." {
                self.stack.push(TriGState::WrappedGraphPossibleEnd);
                self.stack.push(TriGState::Triples);
            } else {
                self.cur_graph = GraphName::DefaultGraph;
            }
        }
    }

    fn emit_quad(&mut self, results: &mut Vec<Quad>) {
        results.push(Quad::new(
            self.cur_subject.last().unwrap().clone(),
            self.cur_predicate.last().unwrap().clone(),
            self.cur_object.last().unwrap().clone(),
            self.cur_graph.clone(),
        ));
    }
}

#[derive(Debug)]
enum TriGState {
    TriGDoc,
    ExpectDot,
    /// Added in SemOps System: after a SPARQL-style directive, which takes no `.`.
    SparqlDirectiveEnd {
        keyword: &'static str,
    },
    BaseExpectIri,
    PrefixExpectPrefix,
    PrefixExpectIri {
        name: String,
    },
    #[cfg(feature = "rdf-12")]
    VersionExpectVersion,
    TriplesOrGraph,
    WrappedGraphBlankNodePropertyListCurrent,
    SubjectBlankNodePropertyListEnd,
    SubjectBlankNodePropertyListAfter,
    SubjectCollectionBeginning,
    SubjectCollectionPossibleEnd,
    WrappedGraphOrPredicateObjectList {
        term: NamedOrBlankNode,
    },
    WrappedGraph,
    WrappedGraphPossibleEnd,
    GraphName,
    GraphNameAnonEnd,
    Triples,
    TriplesBlankNodePropertyListCurrent,
    #[cfg(feature = "rdf-12")]
    MaybePredicateObjectList,
    PredicateObjectList,
    PredicateObjectListEnd,
    PredicateObjectListPossibleContinuation,
    ObjectsList,
    AnnotationBlock {
        #[cfg(feature = "rdf-12")]
        with_reifier: bool,
    },
    #[cfg(feature = "rdf-12")]
    AnnotationEnd {
        with_reifier: bool,
    },
    Verb,
    Object,
    ObjectBlankNodePropertyListCurrent,
    ObjectBlankNodePropertyListEnd,
    ObjectCollectionBeginning,
    ObjectCollectionPossibleEnd,
    LiteralPossibleSuffix {
        value: String,
        emit: bool,
    },
    LiteralExpectDatatype {
        value: String,
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    SubjectReifiedTripleEnd,
    #[cfg(feature = "rdf-12")]
    ObjectReifiedTripleEnd {
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    TripleTermEnd {
        emit: bool,
    },
    #[cfg(feature = "rdf-12")]
    EndOfReifiedTripleBeforeReifier,
    #[cfg(feature = "rdf-12")]
    Reifier {
        triple: Triple,
    },
    #[cfg(feature = "rdf-12")]
    ReifiedTripleSubject {
        is_reified: bool,
    },
    #[cfg(feature = "rdf-12")]
    ReifiedTripleObject {
        is_reified: bool,
    },
    #[cfg(feature = "rdf-12")]
    QuotedAnonEnd,
}

// Added in SemOps System: the recovery change described in vendor/oxttl/PROVENANCE.md.
#[cfg(test)]
mod semops_recovery_tests {
    use crate::{TriGParser, TurtleParser};

    const PREFIX: &str = "@prefix ex: <http://example.org/t#> .\n";

    fn local(term: &str) -> String {
        term.trim_start_matches("<http://example.org/t#")
            .trim_end_matches('>')
            .to_owned()
    }

    /// The subjects read, and how many errors.
    fn turtle(body: &str) -> (Vec<String>, usize) {
        let mut subjects = Vec::new();
        let mut errors = 0;
        for result in TurtleParser::new().for_slice(&format!("{PREFIX}{body}")) {
            match result {
                Ok(triple) => subjects.push(local(&triple.subject.to_string())),
                Err(_) => errors += 1,
            }
        }
        (subjects, errors)
    }

    /// Each quad as `subject@graph`, and how many errors.
    fn trig(body: &str) -> (Vec<String>, usize) {
        let mut quads = Vec::new();
        let mut errors = 0;
        for result in TriGParser::new().for_slice(&format!("{PREFIX}{body}")) {
            match result {
                Ok(quad) => quads.push(format!(
                    "{}@{}",
                    local(&quad.subject.to_string()),
                    local(&quad.graph_name.to_string())
                )),
                Err(_) => errors += 1,
            }
        }
        (quads, errors)
    }

    #[test]
    fn an_error_at_a_statements_dot_does_not_cost_the_next_statement() {
        let tail = "ex:next ex:p ex:o .\nex:last ex:p ex:o .\n";
        for middle in [
            "ex:bad ex:p .\n",
            "ex:bad ex:p ex:o ; ex:q .\n",
            "ex:bad ex:p [ ex:q ex:r .\n",
            "ex:bad ex:p } ex:mid ex:p ex:o .\n",
        ] {
            let (subjects, errors) = turtle(&format!("ex:a ex:p ex:o .\n{middle}{tail}"));
            assert!(
                subjects.contains(&"next".to_owned()) && subjects.contains(&"last".to_owned()),
                "{middle}: {subjects:?}"
            );
            assert_eq!(errors, 1, "{middle}");
        }
    }

    #[test]
    fn an_error_elsewhere_still_recovers_at_the_statements_own_dot() {
        let (subjects, errors) =
            turtle("ex:a ex:p ex:o .\nex:bad ex:p <http://e/not an iri> .\nex:next ex:p ex:o .\n");
        assert_eq!(
            (subjects, errors),
            (vec!["a".to_owned(), "next".to_owned()], 1)
        );
    }

    #[test]
    fn statements_after_an_error_in_a_graph_block_stay_in_its_graph() {
        let (quads, errors) = trig(
            "ex:g {\n  ex:a ex:p ex:o .\n  ex:bad ex:p .\n  ex:next ex:p ex:o .\n}\nex:after ex:p ex:o .\n",
        );
        assert_eq!(quads, ["a@g", "next@g", "after@DEFAULT"]);
        assert_eq!(errors, 1, "no second error at the block's '}}'");
        // After a lexer error, too, and in the default graph's own block.
        let (quads, errors) = trig(
            "GRAPH ex:g { ex:a ex:p ex:o . ex:bad ex:p <not an iri> . ex:next ex:p ex:o . }\n{ ex:b ex:p . ex:c ex:p ex:o }\n",
        );
        assert_eq!(quads, ["a@g", "next@g", "c@DEFAULT"]);
        assert_eq!(errors, 2);
    }

    #[test]
    fn an_error_at_a_graph_blocks_brace_closes_the_block() {
        let (quads, errors) = trig(
            "ex:g { ex:a ex:p ex:o . ex:bad ex:p }\nex:g2 { ex:c ex:p ex:o }\nex:after ex:p ex:o .\n",
        );
        assert_eq!(quads, ["a@g", "c@g2", "after@DEFAULT"]);
        assert_eq!(errors, 1);
    }

    #[test]
    fn a_dot_inside_a_collection_costs_a_second_error_but_no_statement() {
        // The one case measured where resuming after the `.` reads worse than upstream's
        // skip to the next one: `2 )` is then read as the start of a statement.
        let (subjects, errors) = turtle("ex:bad ex:p ( 1 . 2 ) .\nex:next ex:p ex:o .\n");
        assert!(subjects.contains(&"next".to_owned()), "{subjects:?}");
        assert_eq!(errors, 2);
    }

    // pwin/SemopsSystem#101: a short string left open ends at its line, in the lexer, and
    // recovery resumes at the next line.
    const OPEN: &str = "ex:a ex:p ex:o .\nex:c ex:p \"oops .\nex:d ex:p ex:o .\nex:e ex:p \"fine\" .\nex:f ex:p 'also' .\n";

    #[test]
    fn a_short_string_left_open_costs_only_its_own_statement() {
        let (subjects, errors) = turtle(OPEN);
        assert_eq!(subjects, ["a", "d", "e", "f"]);
        assert_eq!(errors, 1, "one error, at the end of the open string's line");
        // With nothing quoted after it, and with Windows line ends.
        let (subjects, errors) = turtle("ex:c ex:p 'oops .\r\nex:d ex:p ex:o .\r\n");
        assert_eq!((subjects, errors), (vec!["d".to_owned()], 1));
        // A bad escape in a string also left open.
        let (subjects, errors) = turtle("ex:c ex:p \"bad \\q .\nex:d ex:p \"x\" .\n");
        assert_eq!((subjects, errors), (vec!["d".to_owned()], 1));
    }

    #[test]
    fn a_short_string_left_open_in_a_graph_block_stays_in_its_graph() {
        let (quads, errors) = trig(&format!("ex:g {{\n{OPEN}}}\nex:after ex:p ex:o .\n"));
        assert_eq!(quads, ["a@g", "d@g", "e@g", "f@g", "after@DEFAULT"]);
        assert_eq!(errors, 1);
    }

    #[test]
    fn a_short_string_left_open_in_n_triples_costs_only_its_line() {
        let text = "<urn:a> <urn:p> <urn:o> .\n<urn:c> <urn:p> \"oops .\n<urn:d> <urn:p> <urn:o> .\n<urn:e> <urn:p> \"fine\" .\n";
        let (mut subjects, mut errors) = (Vec::new(), 0);
        for result in crate::NTriplesParser::new().for_slice(text) {
            match result {
                Ok(triple) => subjects.push(triple.subject.to_string()),
                Err(_) => errors += 1,
            }
        }
        assert_eq!(subjects, ["<urn:a>", "<urn:d>", "<urn:e>"]);
        assert_eq!(errors, 1);
    }

    #[test]
    fn a_statement_over_several_lines_costs_a_second_error_but_no_statement() {
        // Recovery resumes at the line after the open string, which here is the middle of
        // the statement: `ex:q ex:r .` is read as one of its own, and refused.
        let (subjects, errors) = turtle("ex:c ex:p \"oops ;\n   ex:q ex:r .\nex:d ex:p ex:o .\n");
        assert_eq!((subjects, errors), (vec!["d".to_owned()], 2));
    }

    #[test]
    fn a_long_string_left_open_still_runs_to_the_end() {
        // `"""` may hold line breaks, so nothing short of the end tells where it should
        // have closed.
        let (subjects, errors) =
            turtle("ex:a ex:p ex:o .\nex:c ex:p \"\"\"oops .\nex:d ex:p ex:o .\n");
        assert_eq!((subjects, errors), (vec!["a".to_owned()], 1));
    }

    // SPARQL-style directives (pwin/SemopsSystem#120).

    /// The subjects a document gives, without the `@prefix` line, and its error messages.
    fn read(document: &str) -> (Vec<String>, Vec<String>) {
        let mut subjects = Vec::new();
        let mut messages = Vec::new();
        for result in TurtleParser::new().for_slice(document) {
            match result {
                Ok(triple) => subjects.push(local(&triple.subject.to_string())),
                Err(e) => messages.push(e.to_string()),
            }
        }
        (subjects, messages)
    }

    const EX: &str = "<http://example.org/t#>";

    #[test]
    fn a_dot_after_a_sparql_style_directive_says_so() {
        let mut cases = vec![
            (
                format!("PREFIX ex: {EX} .\nex:a ex:p ex:b .\n"),
                "PREFIX takes no closing dot; @prefix ex: <...> . is the form that has one",
            ),
            (
                format!("BASE {EX} .\n<#a> <#p> <#b> .\n"),
                "BASE takes no closing dot; @base <...> . is the form that has one",
            ),
        ];
        #[cfg(feature = "rdf-12")]
        cases.push((
            format!("VERSION \"1.2\" .\nPREFIX ex: {EX}\nex:a ex:p ex:b .\n"),
            "VERSION takes no closing dot; @version \"1.2\" . is the form that has one",
        ));
        for (document, message) in cases {
            let (subjects, messages) = read(&document);
            assert_eq!(messages.len(), 1, "{document}: {messages:?}");
            assert!(messages[0].contains(message), "{document}: {messages:?}");
            // The dot is the only mistake, so the statement after it is read.
            assert_eq!(subjects, ["a"], "{document}");
        }
    }

    #[test]
    fn a_malformed_directive_does_not_take_the_next_line() {
        // Unquoted, then bare: the `@prefix` line below is read, so `ex:` is declared.
        let mut documents = vec![
            format!("PREFIX\n@prefix ex: {EX} .\nex:a ex:p ex:b .\n"),
            format!("PREFIX ex: ex:\n@prefix ex: {EX} .\nex:a ex:p ex:b .\n"),
        ];
        #[cfg(feature = "rdf-12")]
        documents.extend([
            format!("VERSION 1.2\n@prefix ex: {EX} .\nex:a ex:p ex:b .\n"),
            format!("VERSION\n@prefix ex: {EX} .\nex:a ex:p ex:b .\n"),
        ]);
        for document in documents {
            let (subjects, messages) = read(&document);
            assert_eq!(messages.len(), 1, "{document}: {messages:?}");
            assert!(
                messages[0].contains("should be followed by"),
                "{messages:?}"
            );
            assert_eq!(subjects, ["a"], "{document}");
        }
    }

    #[test]
    fn a_sparql_style_directive_may_still_span_lines() {
        let (subjects, messages) = read(&format!("PREFIX ex:\n  {EX}\nex:a ex:p ex:b .\n"));
        assert_eq!((subjects, messages), (vec!["a".to_owned()], vec![]));
        let (subjects, messages) = read(&format!("@prefix ex:\n  {EX} .\nex:a ex:p ex:b .\n"));
        assert_eq!((subjects, messages), (vec!["a".to_owned()], vec![]));
    }

    #[test]
    fn a_document_may_end_straight_after_a_sparql_style_directive() {
        // W3C's turtle-syntax-base-02 and turtle-syntax-prefix-02: the directive is all.
        for document in [
            format!("BASE {EX}\n"),
            format!("PREFIX ex: {EX}"),
            format!("BASE {EX}"),
        ] {
            let (subjects, messages) = read(&document);
            assert_eq!((subjects, messages), (vec![], vec![]), "{document}");
        }
    }

    #[test]
    fn a_dot_after_a_directive_in_trig_keeps_the_block() {
        let mut quads = Vec::new();
        let mut errors = 0;
        let document = format!("PREFIX ex: {EX} .\nex:g {{ ex:a ex:p ex:b }}\n");
        for result in TriGParser::new().for_slice(&document) {
            match result {
                Ok(quad) => quads.push(local(&quad.graph_name.to_string())),
                Err(_) => errors += 1,
            }
        }
        assert_eq!((quads, errors), (vec!["g".to_owned()], 1));
    }
}
