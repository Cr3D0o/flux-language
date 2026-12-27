async fn add(x: i64, y: i64) -> i64 {
    return x + y;
}

async fn flag(x: bool) -> bool {
    return !x;
}

async fn scale(x: f64) -> f64 {
    return x * 2.5;
}

async fn half(x: i32) -> i32 {
    return x / 2;
}

async fn note(x: i64) {
    println(x);
}

async fn fact(n: i64) -> i64 {
    if n <= 1 {
        return 1;
    }
    let sub = fact(n - 1);
    return n * sub.await;
}

async fn outer(x: i64) -> i64 {
    let a = add(x, 10);
    let b = add(x, 20);
    return a.await + b.await;
}

fn consume(t: Task<i64>) -> i64 {
    return t.await + 1;
}

fn inc(x: i64) -> i64 {
    return x + 1;
}

mod async_math {
    pub async fn triple(x: i64) -> i64 {
        return x * 3;
    }
}

fn main() -> i32 {
    let t = add(20, 22);
    println(t.await);
    println(outer(5).await);
    println(consume(outer(30)));
    println(fact(6).await);
    println(flag(false).await);
    println(scale(2.0).await);
    println(half(21).await);
    note(99).await;
    println(add(1, 2).await);
    println(join(add(3, 4)));
    let spawned = spawn inc(41);
    println(spawned.await);
    let mut total: i64 = 0;
    let mut i: i64 = 1;
    while i <= 5 {
        let job = add(i, i * 2);
        total += job.await;
        i += 1;
    }
    println(total);
    let mut reps: i64 = 0;
    let mut j: i64 = 1;
    while j <= 100 {
        let job = add(j, j);
        reps += job.await;
        j += 1;
    }
    println(reps);
    println(async_math::triple(7).await);
    let double = |x: i64| -> i64 {
        return add(x, x).await;
    };
    println(double(8));
    // A local callable named join must not capture postfix .await.
    let join = |x: i64| -> i64 {
        return x + 100;
    };
    println(join(1));
    println(add(2, 3).await);
    return 0;
}
