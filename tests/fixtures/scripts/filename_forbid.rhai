// Forbids paths matching any glob in params().patterns.
fn check_change(ctx) {
    if ctx.kind == "deletion" {
        return;
    }
    for pattern in params().patterns {
        if glob_match(pattern, ctx.path) {
            return violation("Path matches forbidden pattern: " + ctx.path);
        }
    }
}
