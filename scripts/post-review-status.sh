#!/usr/bin/env bash
# Posts the `review` commit status: the verdict of an independent agent review
# of a pull request's diff (docs/08-quality-gates.md, "The review gate").
#
#   scripts/post-review-status.sh <sha> <state> <description>
#   scripts/post-review-status.sh --queue <pr-number> <state> <description>
#
# state: success (the verdict is pass or notes), failure (block), pending
# (the review runs) or error (the review could not run). The ruleset requires
# `review` like `gates`, so a missing or failed review blocks the merge.
#
# The merge queue tests a commit of its own and needs `review` on it too.
# --queue finds the queue's commit for the pull request
# (gh-readonly-queue/<base>/pr-<n>-<head sha>) and posts the verdict there,
# but only when the queued head is the head the review judged: the status on
# the pull request's head must already be the same state.
#
# REVIEW_URL, when set, becomes the status's link (the review's report).
# GH_REPO overrides the repository (default: the one gh resolves here).
set -euo pipefail

die() {
    echo "post-review-status: $*" >&2
    exit 2
}

[ $# -eq 3 ] || [ $# -eq 4 ] || die "usage: $0 [--queue] <sha|pr-number> <state> <description>"
queue=0
if [ "$1" = --queue ]; then
    queue=1
    shift
fi
[ $# -eq 3 ] || die "usage: $0 [--queue] <sha|pr-number> <state> <description>"
target=$1 state=$2 description=$3

case $state in
success | failure | pending | error) ;;
*) die "state must be success, failure, pending or error, not '$state'" ;;
esac
[ -n "$description" ] || die "the description is the verdict's one-line summary; it may not be empty"
[ "${#description}" -le 140 ] || die "the description is ${#description} characters; GitHub keeps 140"

repo=${GH_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}

if [ "$queue" = 1 ]; then
    [[ $target =~ ^[0-9]+$ ]] || die "--queue takes a pull request number, not '$target'"
    head=$(gh api "repos/$repo/pulls/$target" --jq .head.sha)
    base=$(gh api "repos/$repo/pulls/$target" --jq .base.ref)
    reviewed=$(gh api "repos/$repo/commits/$head/statuses" \
        --jq '[.[] | select(.context == "review")][0].state // "none"')
    [ "$reviewed" = "$state" ] ||
        die "PR #$target head $head has review '$reviewed', not '$state': review the head first"
    ref=$(gh api "repos/$repo/git/matching-refs/heads/gh-readonly-queue/$base/pr-$target-$head" \
        --jq '.[0].ref // ""')
    [ -n "$ref" ] || die "PR #$target at $head is not in the merge queue"
    target=$(gh api "repos/$repo/git/${ref#refs/}" --jq .object.sha)
fi

[[ $target =~ ^[0-9a-f]{40}$ ]] || die "the sha must be a full 40-character commit id, not '$target'"

args=(-f "state=$state" -f "context=review" -f "description=$description")
[ -z "${REVIEW_URL:-}" ] || args+=(-f "target_url=$REVIEW_URL")
gh api --method POST "repos/$repo/statuses/$target" "${args[@]}" --jq '"review: " + .state + " on " + .url'
