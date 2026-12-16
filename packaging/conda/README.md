# Conda recipe

`meta.yaml` builds the Python package (`open-bcif` on PyPI) for conda. It's
written for [bioconda](https://bioconda.github.io/), which builds against
conda-forge.

The recipe builds from the PyPI sdist, so update it **after** a release is on PyPI:

1. Set `version` to the new release.
2. Set `sha256` to the sdist's hash, listed on
   https://pypi.org/project/open-bcif/#files.

## Test the recipe locally

```bash
mamba create -p ./cb -c conda-forge conda-build
./cb/bin/conda-build packaging/conda -c conda-forge -c bioconda --python 3.12
```

This compiles the Rust extension, bundles third-party Rust licenses into
`THIRDPARTY.yml` (bioconda requires this for Rust packages), and runs the
recipe's import and version tests.

## Submit to bioconda

The first submission is a pull request to
[bioconda/bioconda-recipes](https://github.com/bioconda/bioconda-recipes) that
adds `recipes/open-bcif/meta.yaml`. After it's merged, bioconda's bot opens
update PRs automatically for new PyPI releases.
