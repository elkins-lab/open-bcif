# Contributing to open-bcif

Thanks for helping. Bug reports, questions, documentation fixes and code are all welcome.

- **Found a bug?** [Open an issue](https://github.com/elkins-lab/open-bcif/issues/new/choose).
  A file that shows the problem, or its PDB ID, helps most.
- **Have a question?** Ask in [Discussions](https://github.com/elkins-lab/open-bcif/discussions).
- **Found a security problem?** Such as a file that crashes the reader or uses far more
  memory than `max_bytes` and `max_rows` should allow.
  [Report it privately](https://github.com/elkins-lab/open-bcif/security/advisories/new).
- **Planning a larger change?** Open an issue first, so we can agree on the approach before
  you spend time on it. Small fixes can go straight to a pull request.

Issues labelled
[good first issue](https://github.com/elkins-lab/open-bcif/labels/good%20first%20issue)
are a good place to start.

## Setting up

You need stable [Rust](https://rustup.rs/), and Python 3.9 or later for the Python package.

```bash
git clone https://github.com/elkins-lab/open-bcif.git
cd open-bcif
cargo test

python3 -m venv .venv
source .venv/bin/activate        # Windows: .venv\Scripts\activate
pip install maturin
pip install -e "./python[test]"
pytest python/tests
```

Changes to the Python files take effect straight away. After changing Rust code, run the
last `pip install` again. The biotite tests are skipped on Python versions before 3.12.

## Where things are

| Folder | Contents |
|---|---|
| `src/` | Rust library and command-line tool (`src/commands/`) |
| `python/src/` | Rust side of the Python package |
| `python/python/open_bcif/` | Python side of the Python package |
| `tests/`, `python/tests/` | Rust and Python tests |
| `docs/src/` | [Documentation site](https://elkins-lab.github.io/open-bcif/) |
| `fuzz/`, `benchmarks/` | Fuzzing and speed comparisons, each with its own README |

## Before you open a pull request

Run what CI runs:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p open-bcif --no-default-features --all-targets -- -D warnings
cargo test
cargo test -p open-bcif --no-default-features
pytest python/tests
```

Then check that:

- a bug fix comes with a test that fails without it;
- a new feature comes with tests and documentation;
- a change users will notice has a line in `CHANGELOG.md` under `## [Unreleased]`. Add that
  heading at the top if it isn't there.

Two rules keep the library dependable:

- **Never lose data silently.** If a value can't be read or written exactly, raise an error.
- **Keep the install small.** numpy is the only required Python dependency. Anything else is
  an optional extra, like pandas and biotite.

Commit messages start with a type, such as `fix:`, `feat:` or `docs:`, and
`feat(python):` for Python-only changes.

By contributing, you agree that your work is released under the project's
[MIT license](LICENSE).
