// Requires every commit to touch a path matching one of params().patterns.
fn check_change(ctx) {
    for pattern in params().patterns {
        if glob_match(pattern, ctx.path) {
            this.found = true;
            return pass("Path matches required pattern: " + ctx.path);
        }
    }
}

fn finalize() {
    if this.found != true {
        return violation("Required file pattern not found in commit. Expected one of: " + params().patterns);
    }
}
