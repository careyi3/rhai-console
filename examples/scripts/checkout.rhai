// Usage: cargo run --example demo -- examples/scripts/checkout.rhai <qty>

fn validate(qty) {
    if qty <= 0 {
        throw `quantity must be positive, got ${qty}`;
    }
    qty
}

fn checkout(qty) {
    let total = math::double(validate(qty));
    print(`checked out ${qty} items, total ${total}`);
}

checkout(parse_int(args[0]));
