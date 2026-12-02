// Forbids deleting lines from, or deleting, files matching params().patterns.
fn check_change(ctx) {
    let is_protected = false;
    for pattern in params().patterns {
        if glob_match(pattern, ctx.path) {
            is_protected = true;
        }
    }
    if !is_protected {
        return;
    }
    if ctx.kind == "deletion" {
        return violation("File deleted (all lines removed): " + ctx.path);
    }
    if ctx.deleted_lines.len() > 0 {
        return violation("Lines deleted in protected file: " + ctx.path);
    }
}
