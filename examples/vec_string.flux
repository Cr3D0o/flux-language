fn main() -> i32 {
    let mut v = vec_new::<i64>();
    v.push(10);
    v.push(20);
    v.push(30);
    println(v.len());
    println(v[0] + v[1] + v[2]);
    let mut w = vec_with_capacity::<i64>(100);
    for i in 0..10 {
        w.push(i * i);
    }
    println(w.len());
    println(w[9]);
    let mut s = string_from("hello");
    s.push_str(", flux");
    println(s);
    let t = "owned";
    let u = t.to_string();
    println(u.len());
    println(u);
    return 0;
}
