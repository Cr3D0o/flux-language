struct P {
    x: i64,
}

impl P {
    fn add_read(&mut self, v: i64) -> i64 {
        self.x += v;
        return self.x;
    }
}

fn touch(r: &Vec<P>) -> i64 {
    return 0;
}

fn mutate(a: i64, v: &mut Vec<P>) -> i64 {
    v.push(P { x: 2 });
    return 1;
}

fn main() -> i32 {
    let mut v = vec_with_capacity::<P>(1);
    v.push(P { x: 1 });
    let r = &v;
    let q = v[0].add_read(mutate(touch(r), &mut v));
    println(q);
    return 0;
}
