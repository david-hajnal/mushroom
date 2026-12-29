# Adopting Mushroom’s release process

Mushroom publishes from a tested candidate commit and promotes that version to the default branch only after the published artifacts pass consumer-side verification. This order matters when merging a version manifest makes clients discover an update immediately. Repos with an independent deployment or catalog can apply the same verification gate before updating that pointer.

This analysis uses the checked-in workflows, runbook, release skill, and local Git history. Remote rulesets, registry visibility, and live deployment were outside the review. Locally, `v0.1.6` resolves to candidate `c3f868a`, which was merged by PR #7 in `3e5d422`.

## How Mushroom ships

| Stage | What Mushroom does | What to carry over |
| --- | --- | --- |
| Freeze | The operator selects one clean, committed release candidate and records its version, branch, SHA, and base. The validator checks the tag and version-bearing files, packaging, and App manifest. | Bind every operation to the same candidate SHA and validate the metadata consumers use. |
| Qualify | Branch CI runs code, frontend, packaging, and native Linux container smoke tests on amd64 and arm64. The operator checks the branch push run for the exact SHA. | Test the installable artifact on every supported platform. Match CI evidence by event, ref, and SHA. |
| Publish | An annotated tag triggers fresh builds at the same SHA. The tag workflow saves the images it smoke-tested and publishes those artifacts as a numeric multi-platform GHCR version. Only its publish job gets package write access. | Publish the artifacts tested in the publishing run, and confine write credentials to that job. |
| Verify | The operator pulls both platforms with isolated Docker credentials and checks architecture, version, and revision labels. The runbook asks for the index digest. | Fetch as a consumer would. Record immutable artifact identifiers and verify the fetched content against the candidate. |
| Promote | The operator opens a PR after successful pulls. CI repeats the pulls when the App manifest changes. The operator merges the reviewed head, verifies the merge, and upgrades Home Assistant separately. | Enforce verification at the point that advertises the update. Verify the merged or deployed state. |

The same tag starts a separate macOS workflow. It packages and tests extracted Apple Silicon and Intel archives, generates checksums, and creates a draft GitHub Release. Its status is independent of Home Assistant promotion. The source archive is a development fallback. These are distribution-specific choices. [Release runbook](RELEASE.md), [App workflow](.github/workflows/app.yml), [macOS workflow](.github/workflows/release-macos.yml), [Public pull verifier](deploy/check-public.sh), [Version validator](deploy/validate-app.py)

## Gaps to address during adoption

- **Branch CI before publication is an operator gate.** The tag workflow reruns checks and native image tests, but its publish condition does not require evidence of a prior branch run. If that prior run is required, enforce it in the publisher or restrict tag creation to an approved release controller. Keep default-branch and tag rules under maintainer control.
- **Version immutability depends on writer discipline.** The registry existence check and index push are separate operations. GitHub concurrency coordinates this publisher for a tag within the repo. Configure registry immutability when available. Otherwise use a single authorized publisher, serialize by destination and version, and restrict other writers. A lookup error other than a confirmed missing version should fail closed.
- **Pulls and the recorded digest are separate operations.** The current verifier pulls by version and checks labels, and the runbook records the digest afterward. Resolve the index digest first, verify each platform through that digest, and confirm the consumer-facing reference still maps to it at promotion. Labels link the artifact to the intended candidate operationally. Add signed provenance if the target repo requires independent verification of build origin.
- **The promotion trigger reflects Home Assistant discovery.** Mushroom reruns verification on changes to one App manifest. Identify every file or action that can advance the consumer-facing version in the target repo, and gate all of those paths. Make required verification run in the target repo’s actual merge or deployment path, including any merge queue.
- **The checked-in commands are tied to 0.1.6.** The release skill adds candidate selection and matching-state resume logic, and lives outside the repository. Put the portable workflow and resume contract in version-controlled repo files so maintainers and automation can use the same procedure.

## Adoption plan

| Phase | Owner | Deliverable and exit condition |
| --- | --- | --- |
| 1. Map distribution | Repo maintainer | Identify the canonical version, tag format, artifact names, destination, supported targets, consumer authentication, and what advertises a new version. Decide whether the default branch, a release record, or a deploy pointer is the promotion boundary. Name a release owner and identify the rollback artifact or backup. |
| 2. Qualify candidates | CI maintainer | Add version and packaging checks and a target matrix. Smoke-test the packaged output through its install or startup entry point. Record the version, candidate SHA, and successful branch run. A bad version or failed target blocks publication. |
| 3. Publish tested artifacts | CI and registry maintainers | Add a protected tag or approved release trigger, a write-scoped publish job, and an artifact handoff from the test jobs. Use unique staging refs where needed and publish a single immutable version. Confirm the final artifact set and record digests or checksums. |
| 4. Verify and promote | Release owner and repo maintainer | Add an independent verifier using the intended consumer’s access. Require it at the promotion boundary and bind approval to the verified SHA and artifact identifiers. Document how to verify the merged or deployed state and how to roll back. |
| 5. Pilot and reuse | Release owner | Run one release in a disposable destination with the real permission and discovery model. Exercise failures and recovery below, then ship one supervised production release. Extract shared workflow logic after validating the interface in a second repo. Pin shared workflows to reviewed revisions and retain repo-owned tests and policy. |

The reusable interface should accept the repo and promotion target, candidate ref and full SHA, version source, artifact destination, supported targets, and repo-owned build and verification commands. Return the version, SHA, CI run links, artifact identifiers, per-target verification results, promotion reference, and final state. A repo with a single binary needs one artifact test and checksum. A private service should verify with the deployment identity. A registry that advertises a package as soon as it is uploaded needs staging plus a tested promotion mechanism where supported.

## Pilot and recovery criteria

- A tag/version mismatch or wrong candidate SHA blocks publication. A failing target blocks the entire artifact set.
- An absent artifact, wrong revision, missing platform, unexpected digest, or consumer-access failure blocks promotion. A parallel attempt cannot replace the released version.
- After an interrupted operation, read the remote tag, workflow, artifact and promotion state before retrying. Resume only from matching evidence. If only staging artifacts exist and the final version is confirmed absent, retry publication from the frozen candidate. If the final version already matches, resume verification. A conflicting tag or artifact stops the release. A defective published version gets a new version.
- Demonstrate rollback by restoring the known-good deployment or backup. For consumers that only upgrade, publish a higher version containing the known-good code. Preserve previously released artifacts for rollback.
- Record the final merge or deploy result and run a post-promotion consumer check. The pilot is complete when a second maintainer can recover the release from the recorded state.
