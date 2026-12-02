#!/bin/bash
source "$(dirname "$0")/lib/test_helpers.sh"

TEST_DIR=$(setup_test "script_params")

REMOTE="${TEST_DIR}/remote"
LOCAL="${TEST_DIR}/local"
# Three rules share one script: two with different params, one without params.
CONFIG="${PROJECT_ROOT}/tests/fixtures/configs/rules_params.json"

output_has() { echo "$OUTPUT" | grep -q "$1"; }

create_remote "$REMOTE"
add_commit_on_remote "$REMOTE" "readme.txt" "hello" "Initial commit"
create_local "$REMOTE" "$LOCAL"
add_commit_on_remote "$REMOTE" "debug.log" "log" "Add log file"
add_commit_on_remote "$REMOTE" "data.bak" "backup" "Add backup file"
fetch_changes "$LOCAL"

assert_fail "Forbidden files fail" run_tool "$CONFIG" "$LOCAL"
OUTPUT=$(get_tool_output "$CONFIG" "$LOCAL")

# Test 1: Each rule uses its own params
assert_output_contains "Log rule reports log file" "$OUTPUT" "no logs: debug.log"
assert_output_contains "Backup rule reports backup file" "$OUTPUT" "no backups: data.bak"
assert_fail "Log rule ignores backup file" output_has "no logs: data.bak"
assert_fail "Backup rule ignores log file" output_has "no backups: debug.log"

# Test 2: params() is available in finalize()
assert_output_contains "finalize reads params" "$OUTPUT" "finalize note: backups checked"

# Test 3: A rule without params gets an empty map and runs without errors
assert_fail "Rule without params runs cleanly" output_has "check_change failed\\|finalize failed"

# Test 4: params must be a JSON object
BAD_CONFIG="${TEST_DIR}/bad_params.json"
echo '{"rules":[{"name":"x","script":"x.rhai","params":[1]}]}' > "$BAD_CONFIG"
assert_fail "Non-object params fail" run_tool "$BAD_CONFIG" "$LOCAL"
OUTPUT=$(run_tool "$BAD_CONFIG" "$LOCAL")
assert_output_contains "Non-object params error" "$OUTPUT" "invalid type: sequence, expected a map"

print_summary
