# Publishing the SDKs

The Python, Node.js and Rust SDKs are published by `.github/workflows/sdk-publish.yml` with **Trusted Publishing**:
each registry trusts that workflow file of `lreyesm1999/LatticeLog`, run in a named GitHub environment, and gives it a
short-lived token through OpenID Connect. No registry token is stored in the repository. The PHP SDK goes to Packagist
through its mirror (`php-package.yml`, tags `php-v*`).

| SDK | Registry | Package | Tag on main | GitHub environment |
|---|---|---|---|---|
| Python (`sdks/python`) | PyPI | `latticelog` | `python-vX.Y.Z[-alpha.N]` | `pypi` |
| Node.js (`sdks/typescript`) | npm | `latticelog` | `node-vX.Y.Z[-alpha.N]` | `npm` |
| Rust (`sdks/rust`) | crates.io | `latticelog` | `rust-vX.Y.Z[-alpha.N]` | `crates-io` |
| PHP (`sdks/php`) | Packagist | `latticelog/latticelog` | `php-vX.Y.Z[-alpha.N]` | none (mirror deploy key) |

## Releasing a version

1. Raise the version in the package (`pyproject.toml` and `latticelog/__init__.py`, `package.json` and
   `package-lock.json`, or `Cargo.toml` and `Cargo.lock`) and add a CHANGELOG entry, in a pull request.
2. After it is merged, tag that commit of main and push the tag:

   ```text
   git tag -a node-v0.1.0-alpha.2 -m "latticelog (npm) 0.1.0-alpha.2"
   git push origin node-v0.1.0-alpha.2
   ```

3. The workflow checks that the tag is on main and names the package's version (Python versions are compared after
   normalization, so `python-v0.1.0-alpha.2` matches `0.1.0a2`), runs the SDK's tests, then publishes.

A version cannot be published twice on any of the three registries. A pre-release (`-alpha.N`) goes to npm under the
dist-tag `alpha` (`npm install latticelog@alpha`), not `latest`; pip and Cargo pick a pre-release only when asked
(`pip install --pre`, `latticelog = "0.1.0-alpha.1"`).

## One-time setup (the owner)

Accounts: PyPI, npm and crates.io accounts with two-factor authentication. crates.io signs in with GitHub and needs a
verified email address before anything can be published.

- **PyPI**, before the first release: *Your account → Publishing → Add a new pending publisher*, GitHub tab: project
  `latticelog`, owner `lreyesm1999`, repository `LatticeLog`, workflow `sdk-publish.yml`, environment `pypi`. The first
  `python-v*` tag creates the project; the pending publisher then becomes the project's trusted publisher.
- **npm**: a trusted publisher is configured on a package that exists. Publish the first version once from a terminal
  with your own account (`cd sdks/typescript && npm ci && npm publish --access public --tag alpha`, with the 2FA prompt),
  then on npmjs.com: *latticelog → Settings → Trusted Publisher → GitHub Actions*: owner `lreyesm1999`, repository
  `LatticeLog`, workflow `sdk-publish.yml`, environment `npm`. Then, under *Publishing access*, choose "Require
  two-factor authentication and disallow tokens", so only the workflow (or you, with 2FA) can publish.
- **crates.io**: trusted publishing also needs the crate to exist. Publish the first version once from a terminal
  (`cargo login` with a token from *Account Settings → API Tokens* limited to `publish-new`, then
  `cd sdks/rust && cargo publish`) and delete the token afterwards. Then on crates.io: *latticelog → Settings → Trusted
  Publishing → Add*: owner `lreyesm1999`, repository `LatticeLog`, workflow `sdk-publish.yml`, environment
  `crates-io`.
- **GitHub**: the environments `pypi`, `npm` and `crates-io` are created on first use. Adding yourself as a required
  reviewer on them (*Settings → Environments*) makes every publish wait for your approval.

The workflow pins third-party actions to a commit (`pypa/gh-action-pypi-publish`, `rust-lang/crates-io-auth-action`).
