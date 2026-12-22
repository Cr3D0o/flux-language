enum Option<T> { None, Some(T) }

fn main() -> i32 {
    let x = Option::Some(true);
    let v = match x {
        Option::Some(true) => 1,
        Option::Some(false) => 2,
        Option::Some(_) => 3,
        Option::None => 4
    };
    return v;
}
