# Publishing Magic Mirror

Only the owner should execute these steps. Run one block at a time from the repository root in Bash or zsh. Stop on errors. Use Git, authenticated GitHub CLI, Docker with Buildx and API 1.49 or newer (platform-aware image inspection), jq, Rust, Node and Python 3 with PyYAML. No registry login is needed on the workstation. Installation and updates use [the App guide](magic_mirror/DOCS.md).

**Keep main on the previous version until the new image passes anonymous pulls.** Use a GitHub ruleset to require PRs into main, block direct pushes including bypasses and require the App checks, both image jobs and promotion once those checks have run. Restrict creation of v* tags to trusted maintainers and prevent updates or deletions. Review workflow changes before tagging. These settings require owner action. CI cannot prevent a direct push on an unprotected branch.

## Release candidate

Check that origin is david-hajnal/mushroom, the index is empty, the remote main is an ancestor and all local commits are intended for public release. Review untracked files individually. Inspect examples, screenshots, fixtures and the entire staged patch privately. Never force-add local settings, private notes, backups or runtime files.

```sh
git fetch origin --tags
git remote get-url origin
git merge-base --is-ancestor origin/main HEAD
git log --oneline origin/main..HEAD
git status --short --branch -uall
git diff --stat
git diff --check
git diff --cached --stat
git check-ignore HA_HANDOVER.md private/home-assistant.yaml .env data/snapshot.json
sh deploy/package-app.sh
python3 deploy/validate-app.py v0.1.5
gh auth status
git tag --list v0.1.5
git ls-remote origin refs/tags/v0.1.5 refs/heads/feature/interactive-lighting
```

Both ref checks should return no matches. Stop if either ref exists or a check fails. Use the existing local candidate branch. Leave unrelated deploy/mirror.sh changes unstaged.

```sh
test "$(git branch --show-current)" = feature/interactive-lighting &&
git add -- Cargo.toml Cargo.lock Dockerfile static/index.html magic_mirror/config.yaml magic_mirror/CHANGELOG.md magic_mirror/DOCS.md magic_mirror/README.md RELEASE.md README.md HA_DEVICES.md deploy/validate-app.py src/api.rs src/config.rs src/main.rs src/home.rs src/lighting.rs static/assets/app.js static/assets/style.css tests/frontend/home.test.cjs tests/app_smoke.py
git diff --cached --check
git diff --cached --stat
git diff --cached
git status --short -uall
```

After reviewing and approving the exact changes, commit and push only the candidate branch.

```sh
git commit -m "Prepare Magic Mirror 0.1.5"
git push -u origin feature/interactive-lighting
```

Define this helper in the same terminal. If a run has not appeared yet, wait and repeat. Check the commit and event in Actions. The branch run must pass before tagging.

```sh
watch_mirror_run() {
  local run_id
  run_id=$(gh run list --commit "$(git rev-parse HEAD)" --event push --limit 30 \
    --json databaseId,workflowName,headBranch \
    --jq ".[] | select(.workflowName == \"App CI and GHCR\" and .headBranch == \"$1\") | .databaseId" | head -1)
  test -n "$run_id" || { echo "Run not found yet"; return 1; }
  gh run watch "$run_id" --exit-status
}
watch_mirror_run feature/interactive-lighting
```

## Publish from the tested commit

Keep the candidate frozen. Confirm no changes since the successful branch run. The tag also triggers the separate macOS draft release workflow. That draft has its own checks and does not control App distribution.

```sh
git diff --exit-code origin/feature/interactive-lighting HEAD
test "$(git rev-parse HEAD)" = "$(git rev-parse origin/feature/interactive-lighting)" &&
  git tag -a v0.1.5 -m "Magic Mirror 0.1.5" &&
  git push origin refs/tags/v0.1.5
watch_mirror_run v0.1.5
gh run list --commit "$(git rev-parse HEAD)"
```

The App workflow validates stable vMAJOR.MINOR.PATCH against the manifest, Cargo, UI, Docker default and changelog. Native Linux runners build and test each variant. Only the tag publish job receives packages write access via GITHUB_TOKEN. It loads the tested artifacts, pushes unique build tags, checks for an existing version and publishes one index under the numeric version. It checks both platform descriptors. No latest tag is required. The source label links the package to this repository. For a pre-existing package check **Manage Actions access** for repository write access. Keep one publisher per package. The existence check and push are separate registry operations.

If a run fails, use `gh run view --log-failed` with its run ID. If only build tags exist, rerun the entire workflow after correcting transient infrastructure problems. If a version exists, inspect it before proceeding. Never delete or overwrite a published version to retry. Use a new patch for changed code or a defective release. Do not remove platform manifests referenced by released indexes.

## Enable public pulls and promote

A public repository can have a private package. Open the package page on macOS with the following command.

```sh
open https://github.com/users/david-hajnal/packages/container/package/mushroom
```

Alternatively use **GitHub profile → Packages → mushroom → Package settings**. Verify the source repository and review every image in the package. Under **Danger Zone → Change visibility → Public**, follow the confirmation prompt. This is a one-time owner UI operation. [GitHub warns that making the package public is irreversible](https://docs.github.com/en/packages/learn-github-packages/configuring-a-packages-access-control-and-visibility).

Run this on the development machine. The script pulls linux/arm64 first and then linux/amd64 using isolated Docker credentials. It verifies architecture, version and release commit. Both results must be true. Record the registry digest.

```sh
bash deploy/check-public.sh 0.1.5 "$(git rev-parse 'v0.1.5^{commit}')"
docker buildx imagetools inspect ghcr.io/david-hajnal/mushroom:0.1.5
```

Only after successful anonymous verification, open the promotion PR. For manifest changes the promotion job repeats both pulls against the PR head. Do not add commits after tagging. Review that main has not diverged before merging.

```sh
gh pr create --base main --head feature/interactive-lighting --title "Release Magic Mirror 0.1.5" --body "Verified public GHCR images for ARM64 and AMD64."
gh pr checks feature/interactive-lighting --watch
gh pr diff feature/interactive-lighting
```

After all required checks pass and the owner approves promotion, merge the reviewed head.

```sh
gh pr merge feature/interactive-lighting --merge --match-head-commit "$(git rev-parse 'v0.1.5^{commit}')"
git fetch origin
git switch main
git merge --ff-only origin/main
```

## Upgrade from 0.1.4

After merge and public pull verification, run in a Home Assistant terminal with the HA CLI.

```sh
ha store reload && ha apps
```

Check that the installed Magic Mirror App shows version 0.1.4 and offers 0.1.5. Stop if either version differs. Enter the full installed slug including the repository prefix at the prompt.

```sh
printf 'Installed Magic Mirror slug > '
read -r slug
case "$slug" in
  *_magic_mirror) ha apps update "$slug" --backup ;;
  *) echo "Unexpected slug, stop here" ;;
esac
```

Keep the existing CalDAV, Recorder and CO₂ settings. Keep lighting controls disabled until the access and simulator checks in magic_mirror/DOCS.md are complete. Run in the same terminal.

```sh
ha apps restart "$slug"
ha apps logs "$slug"
```

Verify calendar events and other readings in Ingress. Keep logs private. If rollback is necessary, restore the 0.1.4 App backup.

## Updates and rollback

Start each subsequent release from current main on a new release/X.Y.Z branch. Update Cargo.toml, run `cargo check` to refresh Cargo.lock, change BUILD_VERSION in Dockerfile, the footer in static/index.html, magic_mirror/config.yaml and the first heading of magic_mirror/CHANGELOG.md. Review and stage the intended files. Repeat validation, branch CI, tag, anonymous verification and PR promotion with the new version. Keep the image field untagged. Supervisor selects the manifest version. See [App configuration](https://contributors.home-assistant.io/apps/reference/configuration/) and [image metadata](https://contributors.home-assistant.io/apps/guides/dockerfile/).

In Home Assistant use **Settings → Apps → Install app → Repositories** from the menu, add `https://github.com/david-hajnal/mushroom`, refresh and install Magic Mirror. Follow the App guide before starting. Back up the App before selecting **Update**. Restore only this App from a known-good backup for immediate recovery. For distribution fixes ship a higher patch with the known-good code.

The optional `sh deploy/package-app.sh` creates a source archive with the image line removed for development hosts. The copy-local-app helper targets a separate local installation over SSH. Neither is part of production installation. Never run a source build on a constrained Home Assistant host.
