struct Bad { items: Vec<i64> }

fn main() -> i32 {
    println(Bad { items: vec_new::<i64>() });
    return 0;
}
