fn widen(x: i32, flag: bool) -> i64 {
    let a = x as i64;
    let b = (a as i32) as i64;
    let c = b as i64;
    if flag {
        if x > 0 {
            return c + 1;
        } else {
            return c + 2;
        }
    } else {
        if x > 0 {
            return c + 10;
        } else {
            return c + 20;
        }
    }
}

fn main() -> i32 {
    let mut s: i64 = 0;
    s += widen(5, true);
    s += widen(-5, true);
    s += widen(7, false);
    s += widen(-7, false);
    println(s);
    return 0;
}
