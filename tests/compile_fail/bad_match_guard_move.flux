fn main() -> i32 {
    let s = string_from("guard-move");
    let out = match 1 {
        1 if { let y = s; false } => string_from("arm1"),
        _ => s
    };
    println(out.len());
    return 0;
}
