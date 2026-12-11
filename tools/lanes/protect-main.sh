#!/usr/bin/env bash
# One-time safety setup for goofect/Goober-vault. Run once on your own computer
# with gh signed in as the repo owner (branch protection needs admin rights).
set -euo pipefail
repo=goofect/Goober-vault
restore=1ea034cb88cbe2c2a5a478cb04ec19caf385c772   # main before any lane work

# 1. Restore point as a tag too (the branch restore/before-lanes-2026-12-11 already exists).
git fetch -q origin
git tag -f before-lanes-2026-12-11 "$restore"
git push origin refs/tags/before-lanes-2026-12-11 || echo "tag already on GitHub"

# 2. Protect main: the "checks" job must pass on an up-to-date branch,
#    no force pushes, no deletion. Applies to admins too.
gh api -X PUT "repos/$repo/branches/main/protection" --input - <<'JSON'
{
  "required_status_checks": { "strict": true, "contexts": ["checks"] },
  "enforce_admins": true,
  "required_pull_request_reviews": null,
  "restrictions": null,
  "allow_force_pushes": false,
  "allow_deletions": false
}
JSON

# 3. Let green pull requests merge on their own, as one squash commit each.
gh api -X PATCH "repos/$repo" -F allow_auto_merge=true -F allow_squash_merge=true -F delete_branch_on_merge=false >/dev/null
echo "main is protected and auto-merge is on"
