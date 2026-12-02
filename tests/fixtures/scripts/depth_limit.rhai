// Forbids params().folders deeper than params().max_depth levels from the repository root.
fn check_change(ctx) {
    if ctx.kind == "deletion" {
        return;
    }
    let p = params();
    let parts = ctx.path.split("/");
    // The last part is the file name, so only folders are checked.
    for i in range(0, parts.len() - 1) {
        let segment = parts[i];
        if segment in p.folders && i + 1 > p.max_depth {
            return violation("Folder '" + segment + "' too deep (depth " + (i + 1) + "): " + ctx.path);
        }
    }
}
