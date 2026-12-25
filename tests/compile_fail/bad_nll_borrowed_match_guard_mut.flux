enum E {
    A,
    B(i64),
}

fn main() -> i32 {
    let mut e = E::B(5);
    let r = &e;
    let y = match r {
        E::B(n) if { e = E::B(9); false } => n,
        E::B(n) => n,
        E::A => 0,
    };
    println(y);
    return 0;
}
