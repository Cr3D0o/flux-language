enum Option<T> { None, Some(T) }

fn main() -> i32 {
    let x = Option::Some(string_from("owned"));
    let n = match x { Option::Some(s) => s.len(), Option::None => 0usize };
    let y = x;
    return n as i32;
}
