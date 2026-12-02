# Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation.

The release workflow is prepared to submit portable releases for automated Authenticode signing after SignPath Foundation approves Clearspace and the repository owner configures the signing service. Each signing request requires manual approval. Releases explicitly label the portable executables as unsigned while signing is disabled. A release with signing enabled requires successful signature verification before publication.

## Team roles

[Mike Ellis (@x1tp)](https://github.com/x1tp) is the maintainer, author, committer, reviewer and signing approver. The reviewer reviews contributions from people without commit access and pays particular attention to build scripts and release workflow changes. The approver reviews every release signing request. The project requires multi-factor authentication for all team members on GitHub and SignPath.

## Privacy policy

Clearspace runs locally on Windows 11. The desktop binaries send no telemetry or analytics and make no outbound network requests of their own. GitHub Actions and SignPath process build artifacts during release production.

## Signing scope

The MIT-licensed project builds `Clearspace.exe` from source on GitHub-hosted `windows-latest` runners. Cargo builds use `--locked` with the dependency versions recorded in `Cargo.lock`. The project signs only its own executables.

The workflow publishes those executables in a portable ZIP. SignPath signs the executables inside the archive. The same build produces a separate unsigned MSIX for Microsoft Store submission. Microsoft signs Store-distributed packages after certification.

Clearspace shows the selected paths and sizes before asking for confirmation to move files to the Recycle Bin. To remove the portable app, delete its extracted folder. A Store installation can be removed from Windows Settings under **Apps → Installed apps**.

## SignPath onboarding

1. Obtain SignPath Foundation approval, connect the repository to the GitHub.com trusted build system and configure signing for releases from the project repository.
2. Configure project `clearspace` with the `release-signing` policy and manual approval. The default artifact configuration must open the outer GitHub artifact ZIP and the nested `Clearspace-<version>-win-x64.zip`, sign the listed executables and return the portable ZIP with its original name and accompanying files intact.
3. Enforce the project product name and consistent product version in SignPath file metadata restrictions. Verify that the embedded executable product version matches the intended release version before requesting signing.
4. Set `SIGNPATH_API_TOKEN` and `SIGNPATH_ORGANIZATION_ID` as GitHub Actions secrets. Set the repository variable `SIGNPATH_ENABLED` to `true` after the project, certificate, approvals and artifact configuration are ready.

The maintainers follow the [SignPath Foundation terms](https://signpath.org/terms) and assist the foundation in investigating potential violations.
