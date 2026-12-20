struct Pair {
    a: i64,
    b: i64,
}

fn main() -> i32 {
    let mut v = vec_with_capacity::<Pair>(2);
    v.push(Pair { a: 1, b: 2 });
    v.push(Pair { a: 3, b: 4 });
    v.push(v[0]);
    println(v.len());
    println(v[2].a);
    println(v[2].b);
    return 0;
}
