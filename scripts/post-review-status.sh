#!/usr/bin/env bash
# Posts the `review` commit status: the verdict of an independent agent review
# of a pull request's diff (docs/08-quality-gates.md, "The review gate").
#
#   scripts/post-review-status.sh <sha> <state> <description>
#   scripts/post-review-status.sh --queue <pr-number> <state> <description>
#   scripts/post-review-status.sh --self-test
#
# state: success (the verdict is pass or notes), failure (block), pending
# (the review runs) or error (the review could not run). The ruleset requires
# `review` like `gates`, so a missing or failed review blocks the merge.
#
# The merge queue tests a commit of its own and needs `review` on it too.
# GitHub names that commit's ref gh-readonly-queue/<base>/pr-<n>-<sha>, where
# the sha is the commit the queue built on (the base branch's head, or the
# queue commit of the entry in front), not the pull request's head. --queue
# posts the verdict on the queue commit of pull request <n> only when all of
# these hold, and names the one that does not:
#
# - the pull request targets the default branch. A review judges
#   `git diff origin/<default>...<head>` whatever the pull request's base is,
#   so its verdict is for a merge into the default branch and no other;
# - the newest `review` status on the pull request's head is the same state;
# - exactly one ref is named pr-<n>-<sha> (pr-2- is not pr-20-);
# - the queue commit has one parent (the queue squashes), and it is the commit
#   that the ref names;
# - its tree is the tree git gives for the reviewed head merged onto that
#   parent. The script fetches both commits into a throwaway repository and
#   runs `git merge-tree` there (git 2.38 or later). A queue commit built from
#   another head of the pull request has another tree and gets no status.
#
# REVIEW_URL, when set, becomes the status's link (the review's report).
# GH_REPO overrides the repository (default: the one gh resolves here).
set -euo pipefail

# The script's git works in a throwaway repository and must not follow a
# caller's GIT_DIR or GIT_INDEX_FILE into another one (scripts/check.sh).
git_env=$(git rev-parse --local-env-vars)
mapfile -t git_env <<<"$git_env"
unset "${git_env[@]}"

die() {
    echo "post-review-status: $*" >&2
    exit 2
}

# Prints the value of the Python expression $1 over the JSON document on stdin, `d`.
json() {
    python3 -I -c 'import json, sys; d = json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"
}

# Prints the API's answer to a GET of repos/<repo>/$1.
api() {
    gh api "repos/$repo/$1" || die "the GitHub API did not answer repos/$repo/$1; nothing posted"
}

work=
trap '[ -z "$work" ] || rm -rf "$work"' EXIT

# Sets `target` to the queue commit of pull request $1, or refuses: see the header.
queue_commit() {
    local pr=$1 state=$2 doc head base default url reviewed prefix ref sha named parents tree merged rc=0
    local -a found=()
    doc=$(api "pulls/$pr")
    doc=$(json "' '.join([d['head']['sha'], d['base']['ref'], d['base']['repo']['default_branch'], d['base']['repo']['clone_url']])" <<<"$doc")
    read -r head base default url <<<"$doc"
    [ "$base" = "$default" ] ||
        die "PR #$pr targets '$base', not the default branch '$default': a review judges the diff against $default, so its verdict is for a merge into $default only"
    # The API lists a commit's statuses newest first.
    doc=$(api "commits/$head/statuses")
    reviewed=$(json "next((s['state'] for s in d if s['context'] == 'review'), 'none')" <<<"$doc")
    [ "$reviewed" = "$state" ] ||
        die "PR #$pr head $head has review '$reviewed', not '$state': review the head first"

    # The API matches refs by prefix; the dash after the number ends it.
    prefix=refs/heads/gh-readonly-queue/$base/pr-$pr-
    doc=$(api "git/matching-refs/${prefix#refs/}")
    doc=$(json "'\n'.join(r['ref'] + ' ' + r['object']['sha'] for r in d)" <<<"$doc")
    while read -r ref sha; do
        if [[ $ref == "$prefix"* && ${ref#"$prefix"} =~ ^[0-9a-f]+$ ]]; then
            found+=("$sha")
            named=${ref#"$prefix"}
        fi
    done <<<"$doc"
    [ "${#found[@]}" -ne 0 ] || die "PR #$pr is not in the merge queue: no ref ${prefix#refs/heads/}<sha>"
    [ "${#found[@]}" -eq 1 ] ||
        die "PR #$pr has ${#found[@]} queue commits (${found[*]}): the queue is rebuilding; run again"
    target=${found[0]}

    work=$(mktemp -d)
    git init -q --bare "$work"
    git -C "$work" fetch -q --no-tags "$url" "$target" "$head" ||
        die "cannot fetch queue commit $target and PR #$pr head $head from $url"
    parents=$(git -C "$work" show -s --format=%P "$target")
    [[ $parents =~ ^[0-9a-f]+$ ]] ||
        die "queue commit $target has the parents '$parents', not one: only a squashed entry is the head's change and nothing else"
    [ "$parents" = "$named" ] ||
        die "queue commit $target has the parent $parents, and its ref names $named: the queue did not build it on the commit it says"
    tree=$(git -C "$work" rev-parse "$target^{tree}")
    merged=$(git -C "$work" merge-tree --write-tree "$parents" "$head" 2>&1) || rc=$?
    [ "$rc" -le 1 ] || die "git merge-tree failed (it needs git 2.38 or later): $merged"
    [ "$rc" -eq 0 ] || merged="a conflict"
    [ "$merged" = "$tree" ] ||
        die "queue commit $target is not PR #$pr head $head merged onto its parent $parents (its tree is $tree, the merge gives $merged): the queue built another head, so the review did not judge this commit"
}

# Offline: a stub gh serves a throwaway repository's pull requests, statuses
# and refs, and records each status it is asked to post.
self_test() {
    local tmp remote m0 m1 h2 h20 q2 q20 q7 q8 moved conflicting posts state
    local -a items
    tmp=$(mktemp -d)
    work=$tmp
    remote=$tmp/remote
    fail() {
        echo "post-review-status self-test: $*" >&2
        exit 1
    }
    g() { git -C "$remote" -c user.name=t -c user.email=t@t "$@"; }
    # commit <message> <file> <line> <text>: sets one line of a file, commits, prints the commit.
    commit() {
        sed -i "$3s/.*/$4/" "$remote/$2"
        g commit -qam "$1"
        g rev-parse HEAD
    }
    # squash <head> <ref>: what the queue builds; commits the head's change onto HEAD under the ref.
    squash() {
        g merge -q --squash "$1" >/dev/null 2>&1
        g commit -qm "squash of $1"
        g update-ref "refs/heads/gh-readonly-queue/master/$2" HEAD
        g rev-parse HEAD
    }
    # pull <number> <head> [base branch]
    pull() {
        g update-ref "refs/pull/$1/head" "$2"
        printf '{"head": {"sha": "%s"}, "base": {"ref": "%s", "repo": {"default_branch": "master", "clone_url": "%s"}}}\n' \
            "$2" "${3:-master}" "$remote" >"$tmp/pulls/$1"
    }
    # reviewed <commit> <state>...: the commit's review statuses, newest first, as the API lists them.
    reviewed() {
        items=('{"context": "gates", "state": "pending"}')
        for state in "${@:2}"; do
            items+=("{\"context\": \"review\", \"state\": \"$state\"}")
        done
        (IFS=, && echo "[${items[*]}]") >"$tmp/statuses/$1"
    }
    # try <case> <commit that gets the status, or ''> <the refusal's reason> <arguments>
    try() {
        local name=$1 want=$2 reason=$3 rc=0 out
        shift 3
        : >"$tmp/posts"
        out=$(GIT_DIR=$tmp/decoy PATH=$tmp/bin:$PATH STUB=$tmp GH_REPO=o/r bash "$0" "$@" 2>&1) || rc=$?
        posts=$(cat "$tmp/posts")
        if [ -n "$want" ]; then
            { [ "$rc" -eq 0 ] && [ "$posts" = "repos/o/r/statuses/$want -f state=success -f context=review -f description=ok" ]; } ||
                fail "$name: exit $rc, posted '$posts', wanted a status on $want: $out"
        else
            { [ "$rc" -eq 2 ] && [ -z "$posts" ] && grep -qF -- "$reason" <<<"$out"; } ||
                fail "$name: exit $rc, posted '$posts', wanted a refusal with '$reason': $out"
        fi
    }

    mkdir -p "$tmp/bin" "$tmp/pulls" "$tmp/statuses"
    git init -q --bare "$tmp/decoy"
    cat >"$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = api ] || exit 64
shift
if [ "$1" = --method ]; then
    [ "$2" = POST ] || exit 64
    echo "${*:3}" >>"$STUB/posts"
    exit 0
fi
path=${1#repos/o/r/}
case $path in
pulls/*) cat "$STUB/$path" ;;
commits/*/statuses)
    sha=${path#commits/}
    cat "$STUB/statuses/${sha%/statuses}" 2>/dev/null || echo '[]'
    ;;
git/matching-refs/*)
    items=()
    while read -r ref sha; do
        [[ $ref != "refs/${path#git/matching-refs/}"* ]] || items+=("{\"ref\": \"$ref\", \"object\": {\"sha\": \"$sha\"}}")
    done < <(git -C "$STUB/remote" for-each-ref --format='%(refname) %(objectname)')
    (IFS=, && echo "[${items[*]}]")
    ;;
*) exit 64 ;;
esac
STUB
    chmod +x "$tmp/bin/gh"
    # A python3 that is a version manager's shim costs more than the cases do.
    ln -s "$(python3 -I -c 'import sys; print(sys.executable)')" "$tmp/bin/python3"

    # master moves after both pull requests branched; the queue holds PR 2 on
    # master's head and PR 20 behind it, on PR 2's queue commit.
    git init -q -b master "$remote"
    seq 1 9 >"$remote/a"
    seq 1 9 >"$remote/b"
    g add .
    g commit -qm base
    m0=$(g rev-parse HEAD)
    h2=$(commit "PR 2" b 9 two)
    g checkout -q "$m0"
    h20=$(commit "PR 20" a 9 twenty)
    g checkout -q master
    g reset -q --hard "$m0"
    m1=$(commit "master moves" a 1 moved)
    g checkout -q --detach
    q2=$(squash "$h2" "pr-2-$m1")
    q20=$(squash "$h20" "pr-20-$q2")
    pull 2 "$h2"
    pull 20 "$h20"
    reviewed "$h2" success
    reviewed "$h20" success

    try "a commit id" "$h20" "" "$h20" success ok
    try "an entry behind another, on a master that moved" "$q20" "" --queue 20 success ok
    try "the entry in front: pr-2- is not pr-20-" "$q2" "" --queue 2 success ok
    try "something that is no pull request number" "" "--queue takes a pull request number" --queue "$h20" success ok

    reviewed "$h20" failure success
    try "a head whose newest review blocks, after one that passed" "" \
        "PR #20 head $h20 has review 'failure', not 'success'" --queue 20 success ok
    reviewed "$h20" success failure
    try "a head whose newest review passes, after one that blocked" "$q20" "" --queue 20 success ok
    rm "$tmp/statuses/$h20"
    try "a head without a review" "" "PR #20 head $h20 has review 'none', not 'success'" --queue 20 success ok

    g checkout -q "$h20"
    moved=$(commit "PR 20, a later head" b 5 later)
    pull 20 "$moved"
    reviewed "$moved" success
    try "a queue commit of an earlier head" "" \
        "queue commit $q20 is not PR #20 head $moved merged onto its parent $q2" --queue 20 success ok
    g checkout -q "$h20"
    conflicting=$(commit "PR 20, a head that conflicts with master" a 1 mine)
    pull 20 "$conflicting"
    reviewed "$conflicting" success
    try "a head that does not merge onto the parent" "" "the merge gives a conflict" --queue 20 success ok

    try "an API that does not answer" "" "the GitHub API did not answer repos/o/r/pulls/99" --queue 99 success ok

    # A queue of another branch holds a commit that would pass every other test.
    g update-ref "refs/heads/gh-readonly-queue/release/pr-5-$m1" "$q2"
    pull 5 "$h2" release
    try "a pull request into a branch that is not the default" "" \
        "PR #5 targets 'release', not the default branch 'master'" --queue 5 success ok

    pull 3 "$h2"
    try "a pull request that is not queued" "" "PR #3 is not in the merge queue" --queue 3 success ok

    g checkout -q "$m1"
    g merge -q --no-ff -m "a merge, not a squash" "$h2"
    q7=$(g rev-parse HEAD)
    g update-ref "refs/heads/gh-readonly-queue/master/pr-7-$m1" "$q7"
    pull 7 "$h2"
    try "a queue commit with two parents" "" "queue commit $q7 has the parents '$m1 $h2', not one" --queue 7 success ok

    # Its tree is the head merged onto its parent, and the ref names another commit.
    g checkout -q "$m1"
    q8=$(squash "$h2" "pr-8-$m0")
    pull 8 "$h2"
    try "a queue commit that is not built on the commit its ref names" "" \
        "queue commit $q8 has the parent $m1, and its ref names $m0" --queue 8 success ok

    g update-ref "refs/heads/gh-readonly-queue/master/pr-2-$m0" "$q7"
    try "two queue commits of one pull request" "" "PR #2 has 2 queue commits" --queue 2 success ok

    [ "$(git -C "$tmp/decoy" count-objects)" = "0 objects, 0 kilobytes" ] ||
        fail "the caller's GIT_DIR received objects: $(git -C "$tmp/decoy" count-objects)"
    echo "post-review-status self-test: ok"
}

if [ "$*" = --self-test ]; then
    self_test
    exit 0
fi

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
    queue_commit "$target" "$state"
fi

[[ $target =~ ^[0-9a-f]{40}$ ]] || die "the sha must be a full 40-character commit id, not '$target'"

args=(-f "state=$state" -f "context=review" -f "description=$description")
[ -z "${REVIEW_URL:-}" ] || args+=(-f "target_url=$REVIEW_URL")
gh api --method POST "repos/$repo/statuses/$target" "${args[@]}" >/dev/null
echo "review: $state on $target"
