# What is not finished {#not-finished}

SemOps System follows a plan with four phases, set out in the proposal it was built from.
This chapter lists the parts of that plan this version does not have, so you can tell a
gap from a mistake, and says what to use meanwhile.

## Packaging

| Not yet | Meanwhile |
|---|---|
| Installers: winget, Homebrew, `.deb`, `.rpm` | The release archives |

## Checks and validation

| Not yet | Meanwhile |
|---|---|
| 8 of the 61 checks in `semops check`, which `semops check --list` names: three need an OWL 2 DL reasoner, five read TARQL queries | The Ontology Quality Suite, `pip install ontology-quality-suite` |
| OWL 2 DL reasoning beyond the OWL 2 RL rules: a class hierarchy a DL reasoner infers, inconsistency RL cannot see | ROBOT's `reason` (HermiT or ELK). `semops profile` says whether OWL 2 RL is complete for an ontology: it is when the ontology is in OWL 2 RL |
| `semops check --inference rdfs`, repairs, HTML reports | The suite |
| One SHACL validator: HOLOS still carries two, beside the `shacl` command | Each works, and they agree on the W3C suites |
| User-defined SHACL-AF functions (`sh:SPARQLFunction`) | Write the logic into the constraint's query |

## Azure

| Not yet | Meanwhile |
|---|---|
| A deployment of the templates to a subscription | The templates are linted and schema-checked in CI; the first deployment confirms resource versions |
| OTLP over gRPC or TLS from the server, so it can send to the Container Apps managed agent or a remote collector directly | An OpenTelemetry Collector beside it, receiving plain HTTP ([chapter 10](10-azure.md#telemetry)) |
| Marketplace listings for the GitHub Action and an Azure DevOps extension | The Helm chart and the Bicep template; `semops check --format junit` or `sarif` in a script step |

## Security

The RDF/XML parser waits for a release built on a fixed `quick-xml`; until then the server
refuses the documents that would trigger its two defects. [Security](09-security.md#known-weaknesses)
has the detail.
