fn mutate_vec(v: &mut Vec<i64>) -> i64 {
    v.push(8);
    return 1;
}

fn main() -> i32 {
    let mut v = vec_with_capacity::<i64>(1);
    v.push(2);
    v[0] += mutate_vec(&mut v);
    return 0;
}
