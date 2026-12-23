# Security policy

## Supported versions

Only the latest release on [GitHub Releases](https://github.com/IconRunner05/flickmark/releases)
gets security fixes. Releases are marked as pre-releases until they are code-signed.

## Reporting a vulnerability

Report it privately through GitHub Security Advisories: open the repository's **Security** tab
and choose **Report a vulnerability**
([direct link](https://github.com/IconRunner05/flickmark/security/advisories/new)).
Do not open a public issue, pull request or discussion about it.

Please include the Flickmark version, the Windows version and build, and the steps that show
the problem. A screenshot or a proof-of-concept file helps.

## What happens next

- I'll reply within 7 days to say whether I can reproduce it.
- I'll fix it and publish an advisory within 90 days of your report. If a fix needs longer,
  I'll agree a new date with you before the 90 days are up.
- After 90 days, or once the fix is released if that is sooner, you are free to publish your
  findings. I'll credit you in the advisory unless you'd rather I didn't.

## What Flickmark does and never does

For IT reviewers, [`docs/security.md`](docs/security.md) lists what the exe does and never does,
and which CI gate, test or review holds each claim. [`ARCHITECTURE.md`](ARCHITECTURE.md) has
the threat model.

## Checking a download

Each release lists `SHA256SUMS` beside the exe, a CycloneDX SBOM of what it was built from, and
a GitHub build-provenance attestation. To check that an exe was built from this repository by
its release workflow:

```sh
gh attestation verify flickmark-X.Y.Z-x64.exe --repo IconRunner05/flickmark
```
