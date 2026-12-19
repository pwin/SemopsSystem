# The SPARQL course's files, pinned for #113

`01-vocabulary.ttl`, `bookshop-trail-owl-dl.ttl` and `bookshop-trail-1.1.ttl` are copied
unchanged from pwin/SPARQL_Course at commit `4d05fc9` (`data/`), the commit SemopsSystem #113
pins. A later commit (pwin/SPARQL_Course#3) changes the last two, so the copies are kept here
rather than fetched.

ROBOT 1.9.10's `validate-profile` (the OWL API's checker) on these files, 17 December 2026:

| file | DL | EL | QL | RL |
|---|---|---|---|---|
| `01-vocabulary.ttl` | in | out, 22 | out, 44 | out, 2 |
| `bookshop-trail-owl-dl.ttl` | in | out, 151 | out, 173 | out, 2 |
| `bookshop-trail-1.1.ttl` | out, 438 | out, 808 | out, 860 | out, 659 |

The numbers are violations. For the RDF 1.1 file ROBOT reports each of its 219 `xsd:gYear` and
`xsd:date` literals twice under DL, and again under each other profile; `tests/profiles.rs`
checks the verdicts there, and the counts where the file is in OWL 2 DL.
