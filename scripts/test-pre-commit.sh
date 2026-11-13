#!/bin/sh
# Exercises the repository pre-commit hook through real Git commits in throwaway repos.
set -eu

repo_root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
hook_path="$repo_root/.githooks/pre-commit"
tmp_root=$(mktemp -d "${TMPDIR:-/tmp}/spool-pre-commit-tests.XXXXXX")
trap 'rm -rf "$tmp_root"' EXIT HUP INT TERM
passes=0

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

pass() {
    passes=$((passes + 1))
    echo "PASS: $*"
}

new_repo() {
    name=$1
    repo="$tmp_root/$name"
    mkdir -p "$repo/Tests" "$repo/.scratch/test-surface-deepening"
    git -C "$repo" init -q
    git -C "$repo" config user.name "Hook Test"
    git -C "$repo" config user.email "hook-test@example.invalid"
    git -C "$repo" config commit.gpgsign false
    printf '# Test migration ledger\n' > "$repo/.scratch/test-surface-deepening/spec.md"
    printf '%s\n' "$repo"
}

install_hook() {
    repo=$1
    test -f "$hook_path" || fail "missing hook source at ${hook_path#$repo_root/}"
    cp "$hook_path" "$repo/.git/hooks/pre-commit"
    chmod +x "$repo/.git/hooks/pre-commit"
}

commit_baseline() {
    repo=$1
    git -C "$repo" add .
    git -C "$repo" commit -q -m baseline
}

write_sample_tests() {
    repo=$1
    shift
    {
        printf '%s\n\n' 'import Testing'
        printf '%s\n' '@Suite struct SampleTests {'
        for name do
            printf '    @Test("%s")\n    func %s() {}\n\n' "$name" "$name"
        done
        printf '%s\n' '}'
    } > "$repo/Tests/SampleTests.swift"
}

assert_output_contains() {
    output=$1
    context=$2
    shift 2
    for expected do
        case "$output" in
            *"$expected"*) ;;
            *)
                printf '%s\n' "$output" >&2
                fail "$context output did not contain: $expected"
                ;;
        esac
    done
}

commit_expecting() {
    expected_outcome=$1
    repo=$2
    shift 2
    if output=$(git -C "$repo" commit -m verified-change 2>&1); then
        actual_outcome=succeeds
    else
        actual_outcome=fails
    fi
    if [ "$actual_outcome" != "$expected_outcome" ]; then
        printf '%s\n' "$output" >&2
        fail "expected commit to $expected_outcome"
    fi
    assert_output_contains "$output" "$actual_outcome commit" "$@"
}

assert_commit_succeeds() {
    repo=$1
    shift
    commit_expecting succeeds "$repo" "$@"
}

assert_commit_fails() {
    repo=$1
    shift
    commit_expecting fails "$repo" "$@"
}

test_counts_test_declarations_only() {
    repo=$(new_repo counts-only)
    write_sample_tests "$repo" kept
    cat >> "$repo/Tests/SampleTests.swift" <<'SWIFT'

func testLegacyNameIsNotADeclaration() {}
SWIFT
    commit_baseline "$repo"
    install_hook "$repo"

    write_sample_tests "$repo" kept
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_succeeds "$repo" "@Test declarations: 1 -> 1"
    pass "counts @Test declarations without double-counting func test names"
}

test_decrease_without_ledger_is_rejected() {
    repo=$(new_repo decrease-without-ledger)
    write_sample_tests "$repo" kept removed
    commit_baseline "$repo"
    install_hook "$repo"

    write_sample_tests "$repo" kept
    git -C "$repo" add Tests/SampleTests.swift
    assert_commit_fails "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger was not updated"
    pass "rejects a declaration decrease when the ledger is unchanged"
}

test_decrease_with_updated_ledger_is_allowed() {
    repo=$(new_repo decrease-with-ledger)
    write_sample_tests "$repo" kept replaced
    commit_baseline "$repo"
    install_hook "$repo"

    write_sample_tests "$repo" kept
    cat >> "$repo/.scratch/test-surface-deepening/spec.md" <<'MARKDOWN'

| Removed | Replacement | Coverage |
| --- | --- | --- |
| `replaced` | `kept` scenario | retained |
MARKDOWN
    git -C "$repo" add Tests/SampleTests.swift .scratch/test-surface-deepening/spec.md
    assert_commit_succeeds "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger updated"
    output=$(git -C "$repo" show --format= --name-only HEAD)
    case "$output" in
        *".scratch/test-surface-deepening/spec.md"*) ;;
        *) fail "ledger update was not committed" ;;
    esac
    pass "allows a declaration decrease recorded in the same commit"
}

test_deleting_ledger_does_not_authorize_decrease() {
    repo=$(new_repo deleted-ledger)
    write_sample_tests "$repo" kept removed
    commit_baseline "$repo"
    install_hook "$repo"

    write_sample_tests "$repo" kept
    rm "$repo/.scratch/test-surface-deepening/spec.md"
    git -C "$repo" add Tests/SampleTests.swift .scratch/test-surface-deepening/spec.md
    assert_commit_fails "$repo" \
        "@Test declarations: 2 -> 1" \
        "migration ledger is missing"
    pass "does not treat deleting the ledger as a documented decrease"
}

test_counts_test_declarations_only
test_decrease_without_ledger_is_rejected
test_decrease_with_updated_ledger_is_allowed
test_deleting_ledger_does_not_authorize_decrease
printf '%s hook test(s) passed.\n' "$passes"
