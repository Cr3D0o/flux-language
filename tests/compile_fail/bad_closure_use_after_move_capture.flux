fn main() -> i32 {
    let s = string_from("hi");
    let f = move || s.len();
    println(s.len());
    println(f());
    0
}
