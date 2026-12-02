// Forbids paths matching params().forbidden and reports violations with params().label.
// finalize() reports params().note when set, to show params are available there too.
fn check_change(ctx) {
    let p = params();
    for pattern in p.forbidden ?? [] {
        if glob_match(pattern, ctx.path) {
            return violation(p.label + ": " + ctx.path);
        }
    }
}

fn finalize() {
    let note = params().note;
    if note != () {
        return warning("finalize note: " + note);
    }
}
