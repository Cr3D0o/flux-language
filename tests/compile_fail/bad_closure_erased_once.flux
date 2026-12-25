fn main() -> i32 {
    let s = string_from("hi");
    let f: fn() -> String = move || s;
    let a = f();
    println(a.len());
    0
}
