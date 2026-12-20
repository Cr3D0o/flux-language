struct Bag {
    name: String,
    count: i64,
}

fn make(n: i64) -> Bag {
    return Bag { name: string_from("made"), count: n };
}

fn main() -> i32 {
    let mut list = vec_new::<Bag>();
    list.push(Bag { name: string_from("a"), count: 1 });
    list.push(Bag { name: string_from("b"), count: 2 });
    println(list[1].count);
    let b = make(5);
    println(b.count);
    let mut vv = vec_new::<Vec<i64>>();
    let mut inner = vec_new::<i64>();
    inner.push(7);
    vv.push(inner);
    println(vv[0][0]);
    return 0;
}
