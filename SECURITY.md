# Security policy

## Supported versions

Security fixes are provided for the current `0.1.x` release series.

## Report a vulnerability

Use **Report a vulnerability** on the repository’s [Security advisories page](https://github.com/x1tp/clearspace/security/advisories) to contact the maintainer privately. If private reporting is unavailable, contact [@x1tp](https://github.com/x1tp) privately to arrange a disclosure channel. Include the affected version, Windows version, reproduction steps and impact. Remove personal data and credentials from attachments. Give the maintainer time to investigate and coordinate a fix before publishing details.

## Verify release downloads

Download `SHA256SUMS.txt` and the desired asset from the same GitHub release. In PowerShell, replace the example filename with the actual asset name and compare the reported hash with that file’s line in `SHA256SUMS.txt`.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\Clearspace-0.1.0-win-x64.zip'
```

The hashes should match exactly, ignoring letter case. If they differ, discard the download. See the [code signing policy](CODE_SIGNING_POLICY.md) and release notes for the signing status.
