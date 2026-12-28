# Test coverage

[![Line coverage](https://img.shields.io/badge/coverage-100.00%25-brightgreen)](../assets/coverage-summary.json)

The README's **coverage** badge reports how many lines of the server's Rust and
of the browser's scripts the tests run.
It is a checked-in measurement; it changes when a contributor recalculates it.
The [published summary](../assets/coverage-summary.json) records the covered and
eligible line counts for every source file, test results, and a hash of the
measured source files.

**100% is required.** `cargo coverage` fails when any eligible line is
uncovered, and lists those lines. The Lint workflow runs it on every pull
request and push to `main`, so a change needs tests for every line it adds.

## Calculate coverage

Get the tools once, then measure from the repository root. `cargo coverage`
needs a current stable Rust, newer than the minimum for reddont itself:

```sh
rustup update stable
rustup component add llvm-tools
cargo install --locked cargo-llvm-cov

cargo coverage
```

Allow localhost listeners: the integration tests start isolated test servers.
Tests use temporary databases and simulated upstream responses; no running
instance or upstream credentials are needed.

`cargo coverage` runs the tool in `dev/test-coverage/`. It builds reddont with
LLVM's coverage counters in `target/coverage`, apart from the usual build, and
runs the unit tests and the whole suite on it. The suite loads copies of the
browser scripts that count their own lines. Counters from the tests and from
every server they start are added up. Every eligible file starts with zero hits,
so files that tests never load remain in the total.

Reports are written to the ignored `coverage/unit/` directory:

| File | Contents |
| --- | --- |
| `summary.json` | Line totals, for Rust and the browser scripts too, per-file counts, test totals, and source hash. |
| `lcov.info` | Per-line coverage for editors and other tools. |
| `raw/` | LLVM's report, the counting copies of the browser scripts, and the lines of them that ran. |

## Metric and scope

```text
line coverage (%) = 100 × total covered lines / total eligible lines
```

An eligible line is one that LLVM has a counter for, or in a browser script,
one that a statement starts on. It is covered when it runs at least once, in any process. Sum the
line counts across files before dividing; do not average file percentages.

The badge counts lines only. At 100%, the tests run every eligible line, but not
necessarily every branch: a line counts once any of its outcomes has run.

The inventory includes every Rust file and every script in `src/public/`,
including untested ones. These exclusions define the badge's scope:

| Exclusion | Reason |
| --- | --- |
| `mod tests` blocks and `tests/` | Tests, fixtures and helpers are not application code. |
| `src/test_hooks.rs` | Lets the suite stand in for Reddit and the clock. A release is built without it. |
| `src/views/scripts/` | Short scripts written into pages, which run only in a browser. Rendering tests check that pages carry them, and the [Playwright checks](index.md#tests) run them. |
| `src/vendor/` | A third-party library's published build. |
| CSS, images, and manifests | Nothing in them runs. |
| `dev/` tooling and `docs/javascripts/` | Development-only code, and this documentation site's script. |

Unit tests run each script in `src/public/` with stand-ins for the browser
features it uses, in `tests/suite/tab/`: the service worker, the comment loader
(`comments.js`), voting (`votes.js`), and replying and editing in place
(`replies.js`, `edits.js`). The separate Playwright harness is not part of this calculation, so its browser activity
does not contribute to the badge.

`cargo llvm-cov` by itself doesn't measure the browser scripts. Use
`cargo coverage` for the badge.

## Refresh the badge

```sh
cargo coverage --update-badge
```

This reruns the calculation and updates the Shields.io badge URLs in `readme.md`
and this guide, plus `docs/assets/coverage-summary.json`. Commit those changes
with the source or test change that affects coverage. The command refuses to
publish a new measurement if tests fail or are skipped, no tests run, a source
file was not measured, the servers' counters are missing, or any line is
uncovered.

Keep the same scope when comparing results. The published source hash changes
when an included file is added, removed, or edited; the per-file counts make
missing files and zero-coverage areas visible.
