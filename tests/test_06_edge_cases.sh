#!/bin/bash
source "$(dirname "$0")/lib/test_helpers.sh"

TEST_DIR=$(setup_test "edge_cases")

# Local repo with no remote, used by the config tests and the no-remote test.
# The config tests need a real repo: run_tool bails out before starting the
# tool when the repo path is not a git repository.
EMPTY_LOCAL="${TEST_DIR}/empty_local"
mkdir -p "$EMPTY_LOCAL"
(cd "$EMPTY_LOCAL"
 git init
 git config user.email "test@example.com"
 git config user.name "Test User"
 git commit --allow-empty -m "Initial commit")

# Test 1: Invalid config file
BAD_CONFIG="$(dirname "$0")/fixtures/configs/invalid_config.json"

assert_fail "Invalid config fails" run_tool "$BAD_CONFIG" "$EMPTY_LOCAL"
OUTPUT=$(run_tool "$BAD_CONFIG" "$EMPTY_LOCAL")
assert_output_contains "Invalid config error" "$OUTPUT" "Failed to parse config file"

# Test 2: Missing config file
# Calls the binary directly: run_tool refuses a config path that does not exist.
OUTPUT=$("$TOOL_BIN" "$EMPTY_LOCAL" "${TEST_DIR}/nonexistent.json" 2>&1); EXIT_CODE=$?
assert_fail "Missing config fails" test "$EXIT_CODE" -eq 0
assert_output_contains "Missing config error" "$OUTPUT" "Failed to read config file"

# Test 3: Empty local repo with no remote
echo '{"rules":[]}' > "${TEST_DIR}/empty_config.json"

assert_fail "No remote branch fails" run_tool "${TEST_DIR}/empty_config.json" "$EMPTY_LOCAL"

# Test: Config still using the removed "type" key is rejected
TYPE_CONFIG="${TEST_DIR}/type_config.json"
echo '{"rules":[{"type":"script","name":"x","enabled":true,"script":"x.rhai"}]}' > "$TYPE_CONFIG"

assert_fail "Config with type key fails" run_tool "$TYPE_CONFIG" "$EMPTY_LOCAL"
OUTPUT=$(run_tool "$TYPE_CONFIG" "$EMPTY_LOCAL")
assert_output_contains "Type key error names the field" "$OUTPUT" 'unknown field `type`'

# Test 4: Detached HEAD state
# Use the fixture in place: its script path is relative to the fixture directory.
REMOTE="${TEST_DIR}/edge_remote"
LOCAL="${TEST_DIR}/edge_local"
CONFIG="$(dirname "$0")/fixtures/configs/rules_no_deletion.json"

create_remote "$REMOTE"
add_commit_on_remote "$REMOTE" "file.txt" "content" "Add file"
create_local "$REMOTE" "$LOCAL"

(cd "$LOCAL" && git checkout HEAD --detach)

assert_fail "Detached HEAD fails" run_tool "$CONFIG" "$LOCAL"
OUTPUT=$(run_tool "$CONFIG" "$LOCAL")
assert_output_contains "Detached HEAD error" "$OUTPUT" "HEAD is detached"

print_summary
