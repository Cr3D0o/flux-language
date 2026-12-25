fn main() -> i32 {
    let s = string_from("hi");
    let f = move || s;
    let a = f();
    let b = f();
    println(a.len() + b.len());
    0
}
