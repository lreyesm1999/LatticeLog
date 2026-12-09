# Release candidate checklist

Check these gates against the Rust build for each release candidate. The
[distribution guide](../deploy/distribution.md) describes the artifact and verification procedures.

## Verification

- [ ] Native CI passes on Linux x64 and ARM64, macOS ARM64 and Windows x64, including SDK interoperability, frozen
      golden files and the independent Python reader. Verify the supported previous release can upgrade.
- [ ] Review durability, recovery, retention, deduplication and tenant isolation tests. Block on silent corruption or
      data loss, false durable acknowledgements, cross-tenant access, unrecoverable crashes, undisclosed evidence
      truncation, critical security regressions or broken supported compatibility.
- [ ] Before stable, validate SDK spool recovery after process kills and engine recovery after power loss.
- [ ] Review dependency and image scans, SBOMs and build provenance. Verify executable checksums and their signature,
      and verify image signatures. Check platform code signing for the executables and MSI before the stable release.
- [ ] Exercise TLS, ingest, read, retry and restart on a real network between machines. Exercise backup, restore, upgrade
      and rollback following the [operations runbook](../operations/runbook.md) and [upgrade guide](../deploy/upgrade.md).
- [ ] Complete the [external security review](../security/pentest-scope.md) and resolve blocking findings before the
      stable release.
- [ ] Repeat release-critical performance measurements on stable hardware and record the version, data, machine
      and method. Use the [native benchmark reports](../benchmarks.md) as the comparison.
- [ ] Have a second reader try the CLI and server quickstarts on a clean install and review the migration and upgrade
      instructions. Confirm that release notes match [CHANGELOG.md](../../CHANGELOG.md).

## Publishing

1. Use the release workflows to build and smoke-test the executables, MSI and server images. Verify the version and
   each published artifact. SDK packages follow their own publication status and versioning.
2. Publish the candidate under a `vX.Y.Z-rc.N` tag. Run it in a representative environment for at least two weeks and
   resolve release blockers before tagging the stable version.
3. Include upgrade and rollback instructions in the stable release notes. Review [maintenance policy](maintenance-policy.md)
   before the first stable release.
