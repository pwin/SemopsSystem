//! `semops`: the SemOps System command.
//!
//! One binary for the whole toolchain. `check` runs the ontology quality checks natively:
//! the registry and its queries are compiled in (`semops-checks`), and the checks run on
//! HOLOS's engine, with no Python and no Java. The other subcommands are the engines'
//! commands, linked in as libraries, so `semops serve` is `holos-server`, `semops query` is
//! `holos query`, `semops validate` is `shacl` and `semops map` is `tarka`, argument for
//! argument.
//!
//! Run under another name, as a copy or link called `holos-server`, `holos`, `shacl` or
//! `tarka`, the binary is that command. One file can then stand in for all five.
//!
//! The command is this library's [`main_with`], so that the `semops-system` Python wheel can
//! carry it too. The binary adds the global allocator (`src/main.rs`).

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use semops_checks::run::{self, Finding, Run};
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod remote;
mod reports;

#[derive(Parser)]
#[command(
    name = "semops",
    version,
    about = "The SemOps System command",
    after_help = concat!(
        "Any argument naming an Azure Storage blob (abfss://, az://, ",
        "https://<account>.blob.core.windows.net/...) is downloaded before the subcommand ",
        "runs, and the subcommand reads the local copy. Credentials come from the AZURE_* ",
        "environment variables or a managed identity."
    )
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// A command's own arguments, passed through untouched: its `--help` is its own.
#[derive(clap::Args)]
struct Forward {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
    args: Vec<OsString>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve SPARQL 1.2 over HTTP, with the Graph Store Protocol (holos-server).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Serve(Forward),
    /// Load RDF files into a persistent store (holos load).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Load(Forward),
    /// Run a SPARQL query over files or a store (holos query).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Query(Forward),
    /// Run a SPARQL update against a store (holos update).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Update(Forward),
    /// Remove a named graph however large, in batches (holos drop).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Drop(Forward),
    /// Validate RDF against SHACL shapes (shacl).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Validate(Forward),
    /// Map CSV, Parquet or Arrow to RDF with TARQL or OTTR (tarka).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Map(Forward),
    /// Store statistics (holos stats).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Stats(Forward),
    /// Write a store out as RDF (holos dump).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Dump(Forward),
    /// Write RDF files in RDFC-1.0 canonical N-Quads, or their dataset hash (holos
    /// canonicalize).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Canonicalize(Forward),
    /// Checkpoint a store (holos backup). With `--to <blob URL>`, upload the checkpoint.
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Backup(Forward),
    /// Copy a store's live data into a fresh one (holos compact).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Compact(Forward),
    /// Write RDFS or OWL 2 RL entailments into their own graph (holos entail).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Entail(Forward),
    /// Run SHACL-AF or SPARQL rules over a store (holos rules).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Rules(Forward),
    /// Say which OWL 2 profiles RDF files are in: DL, EL, QL and RL (holos profile).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Profile(Forward),
    /// Classify RDF files as OWL 2 EL: the class hierarchy, unsatisfiable classes and
    /// individuals' types (holos classify).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Classify(Forward),
    /// Bound what RDF files entail about their individuals under OWL 2 DL, and answer a
    /// query with certain and undecided answers (holos bounds).
    #[command(disable_help_flag = true, disable_version_flag = true)]
    Bounds(Forward),
    /// Upload a file or a directory, such as a checkpoint, to Azure Blob Storage.
    ///
    /// Under a URL ending in `/` the source keeps its own name, as `cp -r` would; otherwise
    /// the URL names it. A directory's files go under that prefix with their paths. Files
    /// stream from disk, a large one in blocks. Credentials come from the AZURE_* environment
    /// variables or a managed identity.
    Upload {
        /// The file or directory to upload.
        from: PathBuf,
        /// The blob, or with a trailing `/` the prefix, to upload to.
        to: String,
    },
    /// Download a blob, or every blob under a prefix, from Azure Blob Storage.
    ///
    /// A URL ending in `/`, or one that names no blob, is a prefix: its blobs are written
    /// under TO with their paths, which is how a checkpoint uploaded by `semops backup --to`
    /// is restored. TO must not exist.
    Download {
        /// The blob, or the prefix.
        from: String,
        /// The file or directory to create.
        to: PathBuf,
    },
    /// Compare two versions of an ontology and suggest a semantic-version bump.
    ///
    /// Classes, properties, subclass edges, disjointness, equivalence, domains, ranges,
    /// property characteristics and rdfs:label/rdfs:comment are compared, as the Ontology
    /// Quality Suite's `version-diff` compares them. Removing or narrowing anything is a
    /// major change; adding or widening is minor; changing only labels and comments is a
    /// patch. Imports are not followed: each file is compared as it stands.
    ///
    /// The release's version claims are checked against the change: an
    /// owl:backwardCompatibleWith when the change is major, an owl:versionInfo that is not
    /// the version in owl:versionIRI, and a version number that moved by less than the change
    /// calls for, or went backwards.
    ///
    /// Exit status: 0, or 1 when the bump is at or above --fail-on, or, with --fail-on given,
    /// a version claim is not borne out; 2 when a file cannot be read.
    Diff {
        /// The earlier version.
        old: PathBuf,
        /// The later version.
        new: PathBuf,
        #[arg(long, value_enum, default_value_t = DiffFormat::Text)]
        format: DiffFormat,
        /// The least bump that fails the run.
        #[arg(long, value_enum, default_value_t = DiffFailOn::Never)]
        fail_on: DiffFailOn,
        /// Write the report here rather than to standard output.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Resolve, govern, materialise and lock a modular ontology's import closure.
    ///
    /// A modular ontology is released as module versions, each a file whose owl:versionIRI
    /// names it, each importing the versions it builds on. `catalog` writes the OASIS XML
    /// catalogue from the release headers; `check` resolves an entry's imports through it,
    /// applies the governance policy's rules, and can write the closure and a lock;
    /// `verify` checks a lock against the catalogue and the files.
    Closure {
        #[command(subcommand)]
        command: ClosureCommand,
    },
    /// Compare TARQL queries' prefixes, and the terms their CONSTRUCT templates build, with an
    /// ontology set.
    ///
    /// The Ontology Quality Suite's `tarql-prefix-alignment`, a report of its own rather than a
    /// check. Each PREFIX a query declares is compared with the prefixes the ontology files
    /// declare: a prefix the ontology set binds to another namespace (namespace_mismatch), a
    /// namespace it declares under another prefix (prefix_name_mismatch), and a namespace it
    /// never mentions (undeclared_namespace). rdf, rdfs, owl, xsd and xml are left out. Then
    /// the classes and properties the CONSTRUCT templates build that the ontology set never
    /// declares, and the IRIs the WHERE clauses name that it does not declare, in a namespace
    /// it declares other terms in (VOC-001's rule; the suite's tool does not read WHERE
    /// clauses). A query that does not parse as SPARQL is listed as not checked, and counts as
    /// a mismatch. Imports are not followed: give every file to be considered.
    ///
    /// Exit status: 0, or 1 with --fail-on-mismatch when anything is reported; 2 when a file
    /// cannot be read.
    PrefixAlignment {
        /// TARQL query files, or folders read for their *.sparql, *.rq, *.tarql and *.tq
        /// files. Repeatable.
        #[arg(long, required = true, num_args = 1.., value_name = "PATH")]
        queries: Vec<PathBuf>,
        /// Ontology files, or folders read for their *.ttl, *.owl, *.rdf, *.xml, *.n3 and *.nt
        /// files. Repeatable.
        #[arg(long, required = true, num_args = 1.., value_name = "PATH")]
        ontology: Vec<PathBuf>,
        /// Another prefix to leave out, beside rdf, rdfs, owl, xsd and xml. Repeatable.
        #[arg(long, value_name = "NAME")]
        ignore_prefix: Vec<String>,
        /// Exit 1 when anything is reported. Without it the exit status is 0 either way.
        #[arg(long)]
        fail_on_mismatch: bool,
        #[arg(long, value_enum, default_value_t = AlignmentFormat::Text)]
        format: AlignmentFormat,
        /// Name the query files read, on standard error, before the report.
        #[arg(short, long)]
        verbose: bool,
    },
    /// Apply the quality checks' repairs to an ontology file.
    ///
    /// Runs the checks, then each finding's quick fix: a SPARQL Update template, bound to the
    /// finding and to the project's standards, run against the file's own triples, one
    /// after another. Repairs that only add triples are appended to a Turtle file as a new
    /// block, which keeps its formatting and comments. Any repair that removes a triple means
    /// the whole file is written out again, without its comments.
    ///
    /// The repaired document goes to standard output, or back to the file with --write, or
    /// to --out; what was repaired goes to standard error. Exit status: 0, or 2 when the
    /// file cannot be read or a repair fails.
    Repair {
        /// The ontology file to repair.
        file: PathBuf,
        /// Repair only this check's findings. Repeatable; the default is every check with a
        /// repair.
        #[arg(long = "check", value_name = "ID")]
        checks: Vec<String>,
        /// Write the repaired document back to the file.
        #[arg(long, conflicts_with = "out")]
        write: bool,
        /// Write the repaired document here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// The language tag of labels a repair adds.
        #[arg(long, default_value = "en")]
        language: String,
        /// The owl:versionInfo a repair adds.
        #[arg(long, default_value = "0.1.0")]
        version_info: String,
        /// The base IRI of an owl:Ontology a repair declares.
        #[arg(long, default_value = "https://example.org/ontology/")]
        ontology_base: String,
        /// Which axiom stays when owl:equivalentClass and rdfs:subClassOf are both asserted
        /// (LOG-003).
        #[arg(long, value_enum, default_value_t = RedundantEquivalencePolicy::KeepEquivalentClass)]
        redundant_equivalence_policy: RedundantEquivalencePolicy,
    },
    /// Run the ontology quality checks over an ontology and its data.
    ///
    /// The files are read into one graph, so declarations in the ontology are checked
    /// against their use in the data and the other way round. Each check has a SHACL shape
    /// and a portable SPARQL query; --engine picks which run, as `ontology-suite check
    /// --engine` does, with the same findings.
    ///
    /// Exit status: 0 when nothing at or above --fail-on was found, 1 when something was,
    /// 2 when the run could not be made or a check failed to execute. A check that fails
    /// to execute finds nothing, which looks exactly like a clean graph, so it never
    /// passes a gate.
    Check {
        /// RDF files: Turtle, N-Triples, RDF/XML, TriG, N-Quads, N3 or JSON-LD, by
        /// extension, optionally gzipped.
        #[arg(required_unless_present = "list")]
        files: Vec<PathBuf>,
        /// Data to check against the ontology the FILES give. Every check reads the two
        /// together, as when all are FILES, and CNF-001 to CNF-005 also compare the data with
        /// the ontology's declarations: classes and properties used but not declared, domain
        /// and range violations, declared classes the data never uses. Repeatable.
        #[arg(long, num_args = 1..)]
        data: Vec<PathBuf>,
        /// TARQL CONSTRUCT queries to review: files, or folders read for their *.sparql,
        /// *.rq, *.tarql and *.tq files. TQL-001 to TQL-005 compare the queries' BIND
        /// statements across files, and with what their CONSTRUCT templates use: a variable
        /// minted differently in two files, a constructed variable never bound, an ?x_IRI
        /// left a string. Query files among the FILES are taken as these. Repeatable.
        #[arg(long, num_args = 1.., value_name = "PATH")]
        queries: Vec<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// The least severe finding that fails the run.
        #[arg(long, value_enum, default_value_t = FailOn::Violation)]
        fail_on: FailOn,
        /// A check's severity, over the registry's default: VOC-001=Violation fails the run
        /// on an undeclared term without failing it on every Warning; `off` drops the
        /// check's findings. Applies to every format and to --fail-on, and over
        /// --severity-policy. Repeatable; an unknown check is an error.
        #[arg(long, value_name = "ID=LEVEL")]
        severity: Vec<String>,
        /// A JSON file of check severities, optionally per named stage: the Ontology Quality
        /// Suite's --severity-policy format, read the same way. Applied to finished
        /// findings; every re-mapping is printed on standard error and kept in the CSV's
        /// declared_severity column, so nothing is relabelled quietly.
        #[arg(long, value_name = "FILE")]
        severity_policy: Option<PathBuf>,
        /// Which stage of --severity-policy to apply. Optional when it has one.
        #[arg(long, value_name = "STAGE")]
        stringency: Option<String>,
        /// Which formulation of the checks runs: the shapes on the SHACL engine, the
        /// portable queries on HOLOS, or both merged. `both` and `sparql` find the same
        /// things, and `both` cross-checks the two formulations; `shacl` alone misses the
        /// checks that have only a query.
        #[arg(long, value_enum, default_value_t = EngineArg::Both)]
        engine: EngineArg,
        /// Add a closure to the graph before the checks run: RDFS's, or OWL 2 RL's (which
        /// includes RDFS's). The checks then see what follows as well as what is said, so
        /// REA-001's disjointness and a domain's types count inferred memberships. The
        /// default, none, checks the asserted triples, as the Ontology Quality Suite does.
        #[arg(long, value_enum, default_value_t = InferenceArg::None)]
        inference: InferenceArg,
        /// Run only this check, by id; repeatable. The others are not run at all, and are
        /// listed on standard error as not asked for, so a run made in stages pays for each
        /// check once. An id the registry does not have is an error.
        #[arg(long = "check", value_name = "ID")]
        checks: Vec<String>,
        /// A project's own registry.json, in place of the embedded one, as the Ontology
        /// Quality Suite's --registry: its checks, each with its id, category and severity.
        #[arg(long = "registry", value_name = "FILE")]
        registry_file: Option<PathBuf>,
        /// A project's own shapes, the *.ttl directly in DIR, in place of the embedded ones,
        /// as the suite's --shapes.
        #[arg(long = "shapes", value_name = "DIR")]
        shapes_dir: Option<PathBuf>,
        /// A project's own queries, every *.rq under DIR, in place of the embedded ones, as
        /// the suite's --sparql-dir. Repeatable.
        #[arg(long = "sparql-dir", value_name = "DIR")]
        sparql_dirs: Vec<PathBuf>,
        /// A module catalogue (OASIS XML, as `semops closure catalog` writes it). In SARIF, a
        /// finding whose origin is a module version the catalogue maps to a file points at
        /// that file, where its focus node is written, rather than at the merged input.
        #[arg(long, value_name = "FILE")]
        catalog: Option<PathBuf>,
        /// Write the report here rather than to standard output.
        #[arg(long)]
        out: Option<PathBuf>,
        /// List the registry's checks and exit.
        #[arg(long)]
        list: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum InferenceArg {
    None,
    Rdfs,
    #[value(name = "owl-rl")]
    OwlRl,
}

impl From<InferenceArg> for run::Inference {
    fn from(inference: InferenceArg) -> Self {
        match inference {
            InferenceArg::None => Self::None,
            InferenceArg::Rdfs => Self::Rdfs,
            InferenceArg::OwlRl => Self::OwlRl,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// One line per finding, then a count by severity.
    Text,
    /// The findings as a JSON array.
    Json,
    /// The suite's `full_results.csv` columns.
    Csv,
    /// JUnit XML: one test case per check, failed by its findings at or above --fail-on,
    /// for test result views such as Azure DevOps's Tests tab.
    Junit,
    /// SARIF 2.1.0: each finding at the line its focus node first appears on, for code
    /// scanning such as GitHub's.
    Sarif,
}

#[derive(Subcommand)]
enum ClosureCommand {
    /// Write the OASIS XML catalogue from each release file's owl:versionIRI, and validate
    /// it.
    ///
    /// Every Turtle file directly in the release folders is read. An entry of the catalogue
    /// already there that no release file declares was written by hand, and is kept.
    /// Exit status: 0, 1 when the catalogue is not valid (an entry's file is missing or
    /// declares another version), 2 when a file cannot be read or two files claim one
    /// version.
    Catalog {
        /// The collection's root.
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// The catalogue to write; ROOT/catalog-v001.xml by default.
        #[arg(long)]
        out: Option<PathBuf>,
        /// A release folder under ROOT. Repeatable; by default core, domains, bridges,
        /// applications, alignments, vendor and modules, those that exist.
        #[arg(long = "folder")]
        folders: Vec<String>,
    },
    /// Check an entry's import closure against the policy; optionally write it and lock it.
    ///
    /// The rules: UNRESOLVED (no catalogue entry for an import), VERSION (the file declares
    /// another owl:versionIRI), UNPINNED (an import names a series IRI), CYCLE, LAYER
    /// (an import from the same or a higher layer), CONFLICT (two versions of one series),
    /// OWNERSHIP (a module declares another series' term), DIRECT (a term used without
    /// importing its owner directly), UNDECLARED (a term the owner's version does not
    /// declare); FANOUT and DEPTH are warnings.
    ///
    /// With --out, a closure that passes is written as closure.trig (one named graph per
    /// module version) and closure.ttl (one merged graph with the closure's own header).
    /// With --lock as well, a lock records the members' file hashes and the closure's
    /// RDFC-1.0 canonical hash. Run `semops entail`, `bounds`, `profile` or `check` over
    /// the closure to reason about it or check it.
    ///
    /// Exit status: 0 pass, 1 a rule failed, 2 an import did not resolve or a file could
    /// not be read.
    Check {
        /// The catalogue.
        #[arg(long)]
        catalog: PathBuf,
        /// The governance policy: TOML, or the workbook's JSON.
        #[arg(long)]
        policy: PathBuf,
        /// The entry: the version IRI to resolve the closure from.
        #[arg(long)]
        entry: String,
        /// Write closure.trig and closure.ttl here, when the closure passes.
        #[arg(long)]
        out: Option<PathBuf>,
        /// The closure's series IRI; ENTRY/closure by default.
        #[arg(long)]
        closure_iri: Option<String>,
        /// Appended to the closure's series IRI to make its version IRI.
        #[arg(long)]
        closure_version: Option<String>,
        /// The closure's rdfs:label; "Import closure of ENTRY" by default.
        #[arg(long)]
        closure_label: Option<String>,
        /// Write a lock here, for the closure written to --out.
        #[arg(long, requires = "out")]
        lock: Option<PathBuf>,
        /// A member's source in the lock, as IRI=TEXT; "local release" otherwise.
        /// Repeatable.
        #[arg(long = "source", value_name = "IRI=TEXT")]
        sources: Vec<String>,
        /// Also write the report, as JSON, here.
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = ClosureFormat::Text)]
        format: ClosureFormat,
    },
    /// Verify a lock against the catalogue and the files.
    ///
    /// Each member must still resolve to the same file, with the same bytes, version IRI and
    /// imports. A version 3 lock's closure, when it is built, must have the same canonical
    /// hash; a version 2 lock, which has none, is verified by its members' file hashes.
    /// Exit status: 0, 1 when something no longer matches, 2 when a file cannot be read.
    Verify {
        /// The lock.
        #[arg(long)]
        lock: PathBuf,
        /// The catalogue.
        #[arg(long)]
        catalog: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum ClosureFormat {
    /// One line per finding, then PASS or FAIL.
    Text,
    /// The report as JSON: the workbook tool's keys, each finding with the module it is
    /// about.
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum AlignmentFormat {
    /// The suite's report: the misalignments, then the undeclared classes and properties.
    Text,
    /// The report as JSON: `prefix_misalignments`, `undeclared_terms` and `is_clean`, with
    /// the suite's field names.
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum DiffFormat {
    /// The suite's report: each kind of change, then the suggested bump.
    Text,
    /// The suite's `diff.json`.
    Json,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum DiffFailOn {
    Major,
    Minor,
    Patch,
    Never,
}

#[derive(Clone, Copy, ValueEnum)]
enum RedundantEquivalencePolicy {
    KeepEquivalentClass,
    KeepSubClassOf,
}

#[derive(Clone, Copy, ValueEnum)]
enum EngineArg {
    Both,
    Sparql,
    Shacl,
}

impl From<EngineArg> for run::Engine {
    fn from(engine: EngineArg) -> Self {
        match engine {
            EngineArg::Both => Self::Both,
            EngineArg::Sparql => Self::Sparql,
            EngineArg::Shacl => Self::Shacl,
        }
    }
}

/// How `semops check` was asked to run and report.
struct Options {
    format: Format,
    fail_on: FailOn,
    severities: Vec<String>,
    severity_policy: Option<PathBuf>,
    stringency: Option<String>,
    out: Option<PathBuf>,
    engine: run::Engine,
    inference: run::Inference,
    /// The checks to run: every one when empty.
    checks: Vec<String>,
    /// A project's own registry, shapes and queries, each in place of the embedded one.
    registry_file: Option<PathBuf>,
    shapes_dir: Option<PathBuf>,
    sparql_dirs: Vec<PathBuf>,
    /// A module catalogue, for SARIF locations in the modules' own files.
    catalog: Option<PathBuf>,
    /// TARQL query files and folders, for TQL-001 to TQL-005.
    queries: Vec<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq)]
enum FailOn {
    #[value(name = "Violation", alias = "violation")]
    Violation,
    #[value(name = "Warning", alias = "warning")]
    Warning,
    #[value(name = "Info", alias = "info")]
    Info,
    #[value(name = "never")]
    Never,
}

fn rank(severity: &str) -> u8 {
    match severity {
        "Violation" => 0,
        "Warning" => 1,
        "Info" => 2,
        _ => 3,
    }
}

/// The `semops` command, given its arguments as the operating system passed them, program
/// name first, and returning its exit status.
///
/// `--max-query-memory` under `semops serve` is enforced only when the caller has
/// installed holos-server's counting allocator and called
/// [`holos_engine::memory::mark_tracking`], as the `semops` binary does.
pub fn main_with(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let args: Vec<OsString> = args.into_iter().collect();
    if let Some(code) = args.first().and_then(|argv0| run_as(argv0, &args)) {
        return code;
    }
    match run_cli(args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("semops: {e:#}");
            ExitCode::from(2)
        }
    }
}

/// The command a copy or link of this binary is named after, run with the whole command
/// line; `None` when the name is not one of them, and the binary is `semops`.
fn run_as(argv0: &OsStr, args: &[OsString]) -> Option<ExitCode> {
    let name = Path::new(argv0).file_stem()?.to_str()?;
    let args = args.iter().cloned();
    Some(match name {
        "holos-server" => serve(args),
        "holos" => holos_cli::main_with(args),
        "shacl" => shacl_cli::main_with(args),
        "tarka" => tarka_cli::main_with(args),
        _ => return None,
    })
}

fn serve(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    match holos_server::main_with(args) {
        Ok(()) => ExitCode::SUCCESS,
        // As holos-server's own `main` reports an error, returning it.
        Err(e) => {
            eprintln!("Error: {e:?}");
            ExitCode::FAILURE
        }
    }
}

/// Runs an engine's command as `semops <name>`, with `forward` as its arguments.
fn forward(name: &str, Forward { args }: Forward) -> ExitCode {
    let argv0 = OsString::from(format!("semops {name}"));
    let with = |first: Vec<OsString>| first.into_iter().chain(args.iter().cloned());
    match name {
        "serve" => serve(with(vec![argv0])),
        "validate" => shacl_cli::main_with(with(vec![argv0])),
        "map" => tarka_cli::main_with(with(vec![argv0])),
        // The rest are holos's commands, under the same names.
        command => holos_cli::main_with(with(vec![argv0, OsString::from(command)])),
    }
}

fn run_cli(args: Vec<OsString>) -> Result<ExitCode> {
    match args.get(1).and_then(|a| a.to_str()) {
        // Their URLs are what they transfer, not inputs to fetch first.
        Some("upload" | "download") => return transfer(Cli::parse_from(args).command),
        Some("backup") if blob_destination(&args[2..]).is_some() => return backup_to_blob(&args),
        _ => {}
    }
    // Blob URLs are fetched before anything parses the arguments, and the files live until
    // the command returns (`remote`).
    let local = remote::localise(args)?;
    let command = Cli::parse_from(local.args.iter().cloned()).command;
    if let Command::Repair {
        file, write: true, ..
    } = &command
        && let Some(url) = local.source_of(file)
    {
        bail!(
            "`repair --write` cannot write back to {}; use --out FILE",
            remote::redact(url)
        );
    }
    let forwarded = match command {
        Command::Serve(f) => ("serve", f),
        Command::Load(f) => ("load", f),
        Command::Query(f) => ("query", f),
        Command::Update(f) => ("update", f),
        Command::Drop(f) => ("drop", f),
        Command::Validate(f) => ("validate", f),
        Command::Map(f) => ("map", f),
        Command::Stats(f) => ("stats", f),
        Command::Dump(f) => ("dump", f),
        Command::Canonicalize(f) => ("canonicalize", f),
        Command::Backup(f) => ("backup", f),
        Command::Compact(f) => ("compact", f),
        Command::Entail(f) => ("entail", f),
        Command::Rules(f) => ("rules", f),
        Command::Profile(f) => ("profile", f),
        Command::Classify(f) => ("classify", f),
        Command::Bounds(f) => ("bounds", f),
        Command::Diff {
            old,
            new,
            format,
            fail_on,
            out,
        } => return diff(&old, &new, format, fail_on, out),
        Command::Closure { command } => return closure(command),
        Command::PrefixAlignment {
            queries,
            ontology,
            ignore_prefix,
            fail_on_mismatch,
            format,
            verbose,
        } => {
            return prefix_alignment(
                &queries,
                &ontology,
                &ignore_prefix,
                fail_on_mismatch,
                format,
                verbose,
            );
        }
        Command::Repair {
            file,
            checks,
            write,
            out,
            language,
            version_info,
            ontology_base,
            redundant_equivalence_policy,
        } => {
            let standards = semops_checks::repair::Standards {
                default_language_tag: language,
                redundant_equivalence_policy: match redundant_equivalence_policy {
                    RedundantEquivalencePolicy::KeepEquivalentClass => "keepEquivalentClass",
                    RedundantEquivalencePolicy::KeepSubClassOf => "keepSubClassOf",
                }
                .to_owned(),
                default_ontology_base_iri: ontology_base,
                default_version_info: version_info,
                ..semops_checks::repair::Standards::default()
            };
            let target = if write { Some(file.clone()) } else { out };
            return repair(&file, &checks, &standards, target);
        }
        check @ Command::Check { .. } => return run_check(check),
        transferring @ (Command::Upload { .. } | Command::Download { .. }) => {
            return transfer(transferring);
        }
    };
    Ok(forward(forwarded.0, forwarded.1))
}

/// `semops upload` and `semops download`.
fn transfer(command: Command) -> Result<ExitCode> {
    let (copied, verb, url) = match command {
        Command::Upload { from, to } => (remote::upload(&from, &to)?, "uploaded", to),
        Command::Download { from, to } => (remote::download(&from, &to)?, "downloaded", from),
        _ => unreachable!("only the transfer commands come here"),
    };
    eprintln!(
        "semops: {verb} {} file{}, {} bytes ({})",
        copied.files,
        if copied.files == 1 { "" } else { "s" },
        copied.bytes,
        remote::redact(&url)
    );
    Ok(ExitCode::SUCCESS)
}

/// The value of `--to` among a command's arguments, when it is a blob URL.
fn blob_destination(args: &[OsString]) -> Option<String> {
    let mut args = args.iter().filter_map(|a| a.to_str());
    while let Some(arg) = args.next() {
        let value = match arg.strip_prefix("--to=") {
            Some(value) => Some(value),
            None if arg == "--to" => args.next(),
            None => None,
        };
        if let Some(value) = value.filter(|v| remote::is_blob_url(v)) {
            return Some(value.to_owned());
        }
    }
    None
}

/// `semops backup --store DIR --to <blob URL>`: a checkpoint, uploaded, then removed.
///
/// The checkpoint is taken beside the store, so on the same filesystem RocksDB hard-links its
/// files: instant, and no disk beyond what the upload reads. It is uploaded as
/// `holos-<UTC time>`, the name `deploy/backup.sh` gives one, under a URL ending in `/`, or
/// to exactly the URL given otherwise, and removed whether or not the upload succeeds.
fn backup_to_blob(args: &[OsString]) -> Result<ExitCode> {
    let url = blob_destination(&args[2..]).expect("checked by the caller");
    let mut store: Option<PathBuf> = None;
    let mut rest: Vec<OsString> = Vec::new();
    let mut it = args[2..].iter();
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--store") => store = it.next().map(PathBuf::from),
            Some(a) if a.starts_with("--store=") => store = Some(PathBuf::from(&a[8..])),
            Some("--to") => {
                it.next();
            }
            Some(a) if a.starts_with("--to=") => {}
            _ => rest.push(arg.clone()),
        }
    }
    let store = store.context("`semops backup` needs --store DIR")?;
    let name = format!("holos-{}", remote::utc_stamp());
    let beside = store
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let store_name = store
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "store".to_owned());
    let local = beside.join(format!(".{store_name}-{name}"));

    let mut argv: Vec<OsString> = ["semops backup", "backup", "--store"]
        .map(OsString::from)
        .into();
    argv.push(store.into_os_string());
    argv.push("--to".into());
    argv.push(local.clone().into_os_string());
    argv.extend(rest);
    let code = holos_cli::main_with(argv);
    if code != ExitCode::SUCCESS {
        let _ = std::fs::remove_dir_all(&local);
        return Ok(code);
    }

    let target = remote::upload_target(Path::new(&name), &url);
    let uploaded = remote::upload_to(&local, &target);
    let removed = std::fs::remove_dir_all(&local);
    let copied = uploaded?;
    removed.with_context(|| format!("removing the local checkpoint {}", local.display()))?;
    eprintln!(
        "semops: uploaded the checkpoint, {} files, {} bytes, to {}",
        copied.files,
        copied.bytes,
        remote::redact(&target)
    );
    Ok(ExitCode::SUCCESS)
}

/// `semops closure catalog`, `check` and `verify`.
/// `semops prefix-alignment`: the suite's `tarql-prefix-alignment`.
fn prefix_alignment(
    queries: &[PathBuf],
    ontology: &[PathBuf],
    ignore: &[String],
    fail_on_mismatch: bool,
    format: AlignmentFormat,
    verbose: bool,
) -> Result<ExitCode> {
    let query_paths: Vec<&std::path::Path> = queries.iter().map(PathBuf::as_path).collect();
    let sources = run::tarql::read(&query_paths)?;
    if verbose {
        eprintln!("{} query file(s):", sources.len());
        for source in &sources {
            eprintln!("    {}", source.path);
        }
    }
    let ontology_paths: Vec<&std::path::Path> = ontology.iter().map(PathBuf::as_path).collect();
    let ontology = run::alignment::Ontology::read(&ontology_paths)?;
    let report = run::alignment::check(&sources, &ontology, &run::alignment::ignored(ignore))?;
    let mut stdout = std::io::stdout().lock();
    match format {
        AlignmentFormat::Text => writeln!(stdout, "{}", report.text())?,
        AlignmentFormat::Json => {
            serde_json::to_writer_pretty(&mut stdout, &report)?;
            writeln!(stdout)?;
        }
    }
    Ok(if fail_on_mismatch && !report.is_clean {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn closure(command: ClosureCommand) -> Result<ExitCode> {
    use semops_closure::{catalog, check, lock, materialise, policy::Policy};
    let mut out = std::io::stdout().lock();
    match command {
        ClosureCommand::Catalog {
            root,
            out: catalog_path,
            folders,
        } => {
            let catalog_path = catalog_path.unwrap_or_else(|| root.join("catalog-v001.xml"));
            let folders = if folders.is_empty() {
                catalog::FOLDERS.iter().map(|f| (*f).to_owned()).collect()
            } else {
                folders
            };
            let generated = catalog::generate(&root, &folders, &catalog_path)?;
            writeln!(
                out,
                "{} catalogue entries written to {}",
                generated.entries.len(),
                catalog_path.display()
            )?;
            for name in &generated.kept {
                writeln!(out, "kept     {name}, which no release file declares")?;
            }
            if generated.problems.is_empty() {
                writeln!(out, "catalogue valid")?;
            } else {
                writeln!(out, "{}", generated.problems.join("\n"))?;
            }
            Ok(ExitCode::from(u8::from(!generated.problems.is_empty())))
        }
        ClosureCommand::Check {
            catalog,
            policy,
            entry,
            out: out_dir,
            closure_iri,
            closure_version,
            closure_label,
            lock: lock_path,
            sources,
            report: report_path,
            format,
        } => {
            let sources = sources
                .iter()
                .map(|s| {
                    s.split_once('=')
                        .map(|(iri, text)| (iri.to_owned(), text.to_owned()))
                        .with_context(|| format!("--source {s}: expected IRI=TEXT"))
                })
                .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
            let policy = Policy::read(&policy)?;
            let report = check::check(&entry, &catalog, &policy)?;
            let json = serde_json::to_string_pretty(&report)? + "\n";
            if let Some(path) = &report_path {
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, &json)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            match format {
                ClosureFormat::Text => writeln!(out, "{}", report.summary())?,
                ClosureFormat::Json => out.write_all(json.as_bytes())?,
            }
            drop(out);
            // What was written goes to standard error when the report is the output.
            let mut said: Box<dyn Write> = match format {
                ClosureFormat::Text => Box::new(std::io::stdout()),
                ClosureFormat::Json => Box::new(std::io::stderr()),
            };
            if let (true, Some(dir)) = (report.valid, &out_dir) {
                let mut naming = materialise::Naming::for_entry(&entry);
                if let Some(iri) = closure_iri {
                    naming.iri = iri;
                }
                naming.version = closure_version;
                if let Some(label) = closure_label {
                    naming.label = label;
                }
                let closure = materialise::materialise(&report, dir, &naming)?;
                writeln!(
                    said,
                    "closure: {} triples -> {}",
                    closure.triples,
                    closure.ttl.display()
                )?;
                if let Some(path) = &lock_path {
                    lock::build(&report, &catalog, Some(&closure), &sources)?.write(path)?;
                    writeln!(said, "lock: {}", path.display())?;
                }
            }
            Ok(ExitCode::from(
                u8::try_from(report.exit_code()).unwrap_or(2),
            ))
        }
        ClosureCommand::Verify {
            lock: path,
            catalog,
        } => {
            let verification = lock::verify(&lock::Lock::read(&path)?, &catalog)?;
            for problem in &verification.problems {
                writeln!(out, "{problem}")?;
            }
            for note in &verification.notes {
                writeln!(out, "NOTE      {note}")?;
            }
            if verification.problems.is_empty() {
                writeln!(
                    out,
                    "PASS: {} matches the catalogue and files",
                    path.display()
                )?;
            }
            Ok(ExitCode::from(u8::from(!verification.problems.is_empty())))
        }
    }
}

fn diff(
    old: &Path,
    new: &Path,
    format: DiffFormat,
    fail_on: DiffFailOn,
    out: Option<PathBuf>,
) -> Result<ExitCode> {
    use semops_checks::diff::{self, Bump};
    let (old_triples, new_triples) = (run::load(&[old])?, run::load(&[new])?);
    let comparison = diff::compare(&old_triples, &new_triples);
    let (bump, problems) = (comparison.bump, &comparison.problems);
    let mut text = match format {
        DiffFormat::Text => comparison.text(&old.to_string_lossy(), &new.to_string_lossy()),
        DiffFormat::Json => serde_json::to_string_pretty(&comparison.json())?,
    };
    text.push('\n');
    match out {
        Some(path) => {
            std::fs::write(&path, &text).with_context(|| format!("writing {}", path.display()))?;
        }
        None => std::io::stdout().lock().write_all(text.as_bytes())?,
    }
    let threshold = match fail_on {
        DiffFailOn::Major => Some(Bump::Major),
        DiffFailOn::Minor => Some(Bump::Minor),
        DiffFailOn::Patch => Some(Bump::Patch),
        DiffFailOn::Never => None,
    };
    Ok(
        if threshold.is_some_and(|t| bump >= t) || (threshold.is_some() && !problems.is_empty()) {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        },
    )
}

fn repair(
    file: &Path,
    checks: &[String],
    standards: &semops_checks::repair::Standards,
    target: Option<PathBuf>,
) -> Result<ExitCode> {
    use semops_checks::repair::{self, Kind};
    let (document, prefixes) = repair::load_document(file)?;
    let original = std::fs::read_to_string(file).unwrap_or_default();
    let turtle = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ttl"));
    let repaired =
        repair::repair_document(document, &prefixes, &original, turtle, checks, standards)?;
    for applied in &repaired.applied {
        let outcome = &applied.outcome;
        eprintln!(
            "{:<8} {}  {}  +{} -{}",
            outcome.check_id,
            applied.focus_node,
            outcome.title,
            outcome.added.len(),
            outcome.removed.len()
        );
    }
    if repaired.applied.is_empty() {
        eprintln!("semops: nothing to repair");
    } else if repaired.rewritten {
        eprintln!(
            "semops: {}, so the document is written out whole, without its comments or layout",
            if repaired
                .applied
                .iter()
                .any(|a| a.outcome.kind == Kind::Replace)
            {
                "a repair removed triples"
            } else {
                "the file is not Turtle"
            }
        );
    }
    let inserts = repaired
        .applied
        .iter()
        .filter(|a| a.outcome.kind == Kind::Insert)
        .count();
    eprintln!(
        "{} repairs: {inserts} insert, {} replace",
        repaired.applied.len(),
        repaired.applied.len() - inserts
    );
    let text = repaired.text;
    match target {
        Some(path) => {
            std::fs::write(&path, &text).with_context(|| format!("writing {}", path.display()))?;
        }
        None => std::io::stdout().lock().write_all(text.as_bytes())?,
    }
    Ok(ExitCode::SUCCESS)
}

fn run_check(command: Command) -> Result<ExitCode> {
    match command {
        Command::Check {
            files,
            data,
            queries,
            format,
            fail_on,
            severity,
            severity_policy,
            stringency,
            engine,
            inference,
            checks,
            registry_file,
            shapes_dir,
            sparql_dirs,
            catalog,
            out,
            list,
        } => {
            if list {
                return list_checks().map(|()| ExitCode::SUCCESS);
            }
            check(
                &files,
                &data,
                Options {
                    format,
                    fail_on,
                    severities: severity,
                    severity_policy,
                    stringency,
                    out,
                    engine: engine.into(),
                    inference: inference.into(),
                    checks,
                    registry_file,
                    shapes_dir,
                    sparql_dirs,
                    catalog,
                    queries,
                },
            )
        }
        _ => unreachable!("run_cli passes only `check` here"),
    }
}

/// The registry's checks, each with how it runs here: `sparql`, `shacl` and `native` (under
/// every engine), joined with `+`, or `not run`, with the reasons at the end.
fn list_checks() -> Result<()> {
    let registry = semops_checks::Registry::builtin();
    let coverage = run::coverage(registry)?;
    let mut stdout = std::io::stdout().lock();
    for (check, how) in registry.checks().iter().zip(&coverage) {
        writeln!(
            stdout,
            "{:<8} {:<10} {:<12} {:<21} {}",
            check.id,
            check.default_severity,
            check.category,
            how.summary(),
            check.title
        )?;
    }
    let running = coverage.iter().filter(|c| c.runs()).count();
    let with_data = coverage.iter().filter(|c| c.with_data).count();
    let with_queries = coverage.iter().filter(|c| c.with_queries).count();
    let left = coverage.len() - running;
    writeln!(
        stdout,
        "{} checks, from {}; {running} run ({with_data} of them only with --data or --queries, \
         {with_queries} only with --queries), {left} do not{}",
        registry.checks().len(),
        semops_checks::SUITE,
        if left == 0 { "." } else { ":" }
    )?;
    // Grouped by reason, in the order the reasons first appear.
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for c in coverage.iter().filter(|c| !c.runs()) {
        let reason = c.not_run.unwrap_or("not run");
        match reasons.iter_mut().find(|(r, _)| *r == reason) {
            Some((_, ids)) => ids.push(&c.id),
            None => reasons.push((reason, vec![&c.id])),
        }
    }
    for (reason, ids) in reasons {
        writeln!(stdout, "  {}: {reason}", ids.join(", "))?;
    }
    Ok(())
}

/// The severities a run applies, and what to call them when it prints what they changed: a
/// policy's stage, with `--severity` on top. `None` when there are none.
fn severities_for(
    registry: &semops_checks::Registry,
    inline: &[String],
    policy: Option<&std::path::Path>,
    stringency: Option<&str>,
) -> Result<(run::Severities, Option<String>)> {
    let (mut severities, mut applied_by) = match policy {
        Some(path) => {
            let policy = run::Policy::load(path)?;
            let (stage, resolved) = policy.resolve(stringency)?;
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            (
                run::Severities::new(registry, resolved)?,
                Some(format!("Severity policy '{stage}' from {name}")),
            )
        }
        None if stringency.is_some() => {
            bail!(
                "--stringency needs --severity-policy; there is no default policy to take a stage from"
            )
        }
        None => (run::Severities::default(), None),
    };
    if !inline.is_empty() {
        severities = severities.layered(run::Severities::parse(registry, inline)?);
        applied_by = Some(applied_by.map_or_else(
            || "Severity overrides from --severity".to_owned(),
            |by| format!("{by}, with --severity"),
        ));
    }
    Ok((severities, applied_by))
}

fn check(files: &[PathBuf], data: &[PathBuf], options: Options) -> Result<ExitCode> {
    let Options {
        format,
        fail_on,
        severities,
        severity_policy,
        stringency,
        out,
        engine,
        inference,
        checks,
        registry_file,
        shapes_dir,
        sparql_dirs,
        catalog,
        queries,
    } = options;
    // Query files among the FILES go to the TARQL checks with --queries.
    let (query_files, files): (Vec<PathBuf>, Vec<PathBuf>) = files
        .iter()
        .cloned()
        .partition(|f| run::tarql::is_query_file(f));
    if files.is_empty() {
        if query_files.is_empty() && queries.is_empty() {
            bail!("no files to check");
        }
        bail!(
            "no RDF files to check: the TARQL checks run beside the ontology's, so give the \
             ontology too"
        );
    }
    let query_paths: Vec<&std::path::Path> = queries
        .iter()
        .chain(&query_files)
        .map(PathBuf::as_path)
        .collect();
    // Read before the checks run, so a missing query file fails at once.
    let query_sources = run::tarql::read(&query_paths)?;
    let given = run::Given {
        data: !data.is_empty(),
        queries: !query_sources.is_empty(),
    };
    // Each module version's file, for SARIF locations in the modules' own files.
    let modules: std::collections::BTreeMap<String, PathBuf> = match &catalog {
        Some(path) => semops_closure::catalog::load(path)?.into_iter().collect(),
        None => std::collections::BTreeMap::new(),
    };
    let sparql_refs: Vec<&std::path::Path> = sparql_dirs.iter().map(PathBuf::as_path).collect();
    let bundle = semops_checks::Checks::from_paths(
        registry_file.as_deref(),
        shapes_dir.as_deref(),
        &sparql_refs,
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let registry = &bundle.registry;
    // Before anything is read, so a misspelt check id or stage fails at once.
    let (severities, applied_by) = severities_for(
        registry,
        &severities,
        severity_policy.as_deref(),
        stringency.as_deref(),
    )?;
    let paths: Vec<&std::path::Path> = files.iter().map(PathBuf::as_path).collect();
    // Where each triple came from, a named graph or a file, for each finding's origins.
    let (mut triples, mut origins) = run::load_with_origins(&paths)?;
    // The TARQL checks, the sketch's conformance among them, read the ontology as asserted,
    // as the suite's sketch stage does.
    let tarql = if given.queries {
        Some(run::tarql::check(
            &query_sources,
            &triples,
            registry,
            &bundle.queries,
        )?)
    } else {
        None
    };
    let selection = if checks.is_empty() {
        run::Selection::all()
    } else {
        run::Selection::only(&checks, registry)?
    };
    let mut report = if data.is_empty() {
        let entailed = run::infer(&triples, inference)?;
        triples.extend(entailed);
        run::check_selected(&triples, None, &bundle, engine, &selection)?
    } else {
        let data_paths: Vec<&std::path::Path> = data.iter().map(PathBuf::as_path).collect();
        let (mut data_triples, data_origins) = run::load_with_origins(&data_paths)?;
        origins.extend(data_origins);
        // The closure of the two together goes with the data: what the ontology's axioms
        // entail about it is what CNF-001 to CNF-005 compare.
        let both: Vec<_> = triples.iter().chain(&data_triples).cloned().collect();
        data_triples.extend(run::infer(&both, inference)?);
        run::check_selected(&triples, Some(&data_triples), &bundle, engine, &selection)?
    };
    if let Some(mut tarql) = tarql {
        if !selection.is_all() {
            tarql.findings.retain(|f| {
                f.check_id
                    .as_deref()
                    .is_some_and(|id| selection.includes(id))
            });
        }
        report.extend(tarql);
    }
    run::attribute(&mut report.findings, &origins);
    let changes = report.set_severities(&severities);
    if let Some(applied_by) = &applied_by {
        // Printed, always, on the run that did it: a policy that changed what blocks a build
        // quietly is what it must never be.
        eprintln!("{applied_by}: {} check(s) re-mapped", changes.len());
        for change in &changes {
            eprintln!("  {}", change.describe());
        }
        if changes.is_empty() {
            // Usually a wrong stage or a stale id list, and otherwise indistinguishable from a
            // correct run.
            eprintln!(
                "warning: {applied_by} changed nothing: none of its {} check(s) produced a \
                 finding whose severity differed. Check the stage name if that is a surprise.",
                severities.len()
            );
        }
    }

    // The rank at or below which a finding fails the run (0 Violation, 1 Warning, 2 Info).
    let threshold = match fail_on {
        FailOn::Violation => Some(0),
        FailOn::Warning => Some(1),
        FailOn::Info => Some(2),
        FailOn::Never => None,
    };
    let mut buffer = Vec::new();
    match format {
        Format::Text => write_text(&mut buffer, &report)?,
        Format::Json => {
            serde_json::to_writer_pretty(&mut buffer, &report.findings)?;
            buffer.push(b'\n');
        }
        Format::Csv => write_csv(&mut buffer, &report.findings)?,
        Format::Junit => {
            let coverage = run::coverage_of(registry, &bundle.queries, &bundle.shapes)?;
            buffer.extend_from_slice(
                reports::junit(&report, registry, &coverage, engine, given, threshold, rank)
                    .as_bytes(),
            );
        }
        Format::Sarif => {
            serde_json::to_writer_pretty(
                &mut buffer,
                &reports::sarif(&report, registry, &files, &modules),
            )?;
            buffer.push(b'\n');
        }
    }
    match out {
        Some(path) => {
            std::fs::write(&path, &buffer).with_context(|| format!("writing {}", path.display()))?
        }
        None => std::io::stdout().lock().write_all(&buffer)?,
    }

    // What did not run, on standard error, so no format's report reads as every check's. One
    // line per reason; `--list` names the checks.
    let skipped = run::not_run_selected(&bundle, engine, given, &selection)?;
    if !skipped.is_empty() {
        let total = registry.checks().len();
        eprintln!(
            "semops: {} of the registry's {total} checks ran; `semops check --list` names the {} that did not:",
            total - skipped.len(),
            skipped.len()
        );
        let mut reasons: Vec<(&str, usize)> = Vec::new();
        for (_, why) in &skipped {
            match reasons.iter_mut().find(|(r, _)| r == why) {
                Some((_, n)) => *n += 1,
                None => reasons.push((why, 1)),
            }
        }
        for (why, n) in reasons {
            eprintln!("  {n:>2}  {why}");
        }
    }

    let failed: Vec<_> = report
        .queries
        .iter()
        .filter(|q| q.error.is_some())
        .collect();
    for query in &failed {
        eprintln!(
            "semops: check {} did not run ({}): {}",
            query.id,
            query.path,
            query.error.as_deref().unwrap_or_default()
        );
    }
    if !failed.is_empty() {
        return Ok(ExitCode::from(2));
    }
    let gated = threshold.is_some_and(|threshold| {
        report
            .findings
            .iter()
            .any(|f| rank(&f.severity) <= threshold)
    });
    Ok(if gated {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn write_text(out: &mut impl Write, report: &Run) -> Result<()> {
    for f in &report.findings {
        writeln!(
            out,
            "{:<9} {:<8} {}  {}",
            f.severity,
            f.check_id.as_deref().unwrap_or("UNMAPPED"),
            if f.focus_is_blank {
                "[a blank node]"
            } else {
                &f.focus_node
            },
            f.message
        )?;
        if !f.origins.is_empty() {
            let described = if f.basis == Some("focus") {
                " (where its focus node is described)"
            } else {
                ""
            };
            writeln!(out, "{:<18} from {}{described}", "", f.origins.join(", "))?;
        }
        if let Some(file) = &f.source_file {
            match f.line {
                Some(line) => writeln!(out, "{:<18} at {file}:{line}", "")?,
                None => writeln!(out, "{:<18} in {file}", "")?,
            }
        }
    }
    let count = |s: &str| report.findings.iter().filter(|f| f.severity == s).count();
    writeln!(
        out,
        "{} findings: {} Violation, {} Warning, {} Info",
        report.findings.len(),
        count("Violation"),
        count("Warning"),
        count("Info"),
    )?;
    Ok(())
}

/// The suite's `full_results.csv`, column for column, so whatever reads that reads this.
fn write_csv(out: &mut impl Write, findings: &[Finding]) -> Result<()> {
    let mut writer = csv::Writer::from_writer(out);
    writer.write_record([
        "check_id",
        "category",
        "title",
        "severity",
        "declared_severity",
        "focus_node",
        "path",
        "value",
        "message",
        "remediation",
        "sources",
        "source_file",
        "line",
    ])?;
    for f in findings {
        writer.write_record([
            f.check_id.as_deref().unwrap_or("UNMAPPED"),
            f.category.as_deref().unwrap_or("unmapped"),
            f.title.as_deref().unwrap_or(""),
            &f.severity,
            f.declared_severity.as_deref().unwrap_or(""),
            &f.focus_node,
            f.path.as_deref().unwrap_or(""),
            f.value.as_deref().unwrap_or(""),
            &f.message,
            f.remediation.as_deref().unwrap_or(""),
            &f.sources.join("+"),
            f.source_file.as_deref().unwrap_or(""),
            &f.line.map(|l| l.to_string()).unwrap_or_default(),
        ])?;
    }
    writer.flush()?;
    Ok(())
}
