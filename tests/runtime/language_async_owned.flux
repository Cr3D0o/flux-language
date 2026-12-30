struct Item { name: String, score: i64 }
enum Msg { Text(String), Num(i64) }

trait Scored {
    fn score(&self) -> i64;
}

impl Scored for Item {
    fn score(&self) -> i64 {
        return self.score;
    }
}

async fn echo(s: String) -> String {
    return s;
}

async fn make_item(n: i64) -> Item {
    let s = string_from("item");
    return Item { name: s, score: n };
}

async fn score_item(it: Item) -> i64 {
    return it.score + it.name.len() as i64;
}

async fn build_vec(n: i64) -> Vec<i64> {
    let mut v = vec_new::<i64>();
    let mut i: i64 = 0;
    while i < n {
        v.push(i);
        i += 1;
    }
    return v;
}

async fn sum_vec(v: Vec<i64>, bias: i64) -> i64 {
    let mut total = bias;
    let mut i: i64 = 0;
    while i < v.len() as i64 {
        total += v[i];
        i += 1;
    }
    return total;
}

async fn make_msg(tag: String) -> Msg {
    return Msg::Text(tag);
}

async fn generic_id<T>(x: T) -> T {
    return x;
}

async fn keep_first<T>(x: T, y: T) -> T {
    return x;
}

async fn run_scored<T: Scored>(x: T) -> i64 {
    return x.score() + 1;
}

async fn make_task(s: String) -> Task<String> {
    return echo(s);
}

fn spawn_echo(s: String) -> String {
    return s;
}

fn spawn_item_score(it: Item) -> i64 {
    return it.score;
}

fn generic_echo<T>(x: T) -> T {
    return x;
}

struct Counter { n: i64, tag: String }

impl Counter {
    async fn new(tag: String, n: i64) -> Counter {
        return Counter { n: n, tag: tag };
    }
    fn tag_len(&self) -> i64 {
        return self.tag.len() as i64;
    }
    async fn total(self, extra: i64) -> i64 {
        return self.n + self.tag.len() as i64 + extra;
    }
}

struct Boxed<T> { value: T }

impl<T> Boxed<T> {
    async fn discard(self, extra: i64) -> i64 {
        return extra;
    }
    async fn from_value(value: T) -> Boxed<T> {
        return Boxed { value: value };
    }
    async fn keep<U>(self, other: U) -> U {
        return other;
    }
}

fn main() -> i32 {
    println(generic_id(string_from("owned")).await);
    println(keep_first::<String>(string_from("keep"), string_from("drop")).await);
    let item = make_item(5).await;
    println(item.name);
    println(item.score);
    println(score_item(item).await);
    let v = build_vec(5).await;
    println(v.len());
    println(sum_vec(v, 100).await);
    let msg = make_msg(string_from("msg")).await;
    match msg {
        Msg::Text(t) => println(t),
        Msg::Num(n) => println(n)
    }
    let c = Counter::new(string_from("abc"), 10).await;
    println(c.total(5).await);
    let c2 = Counter::new(string_from("abc"), 10).await;
    println(c2.total(c2.tag_len()).await);
    let ab: Boxed<String> = Boxed::<String>::from_value(string_from("assoc")).await;
    let b2: Boxed<String> = ab;
    println(b2.discard(7).await);
    println(run_scored(Item { name: string_from("scored"), score: 50 }).await);
    let inner = make_task(string_from("nested")).await;
    println(inner.await);
    let sp1 = spawn spawn_echo(string_from("spawned"));
    println(sp1.await);
    let sp2 = spawn spawn_item_score(Item { name: string_from("spawnitem"), score: 11 });
    println(sp2.await);
    let sp3 = spawn generic_echo::<String>(string_from("spawngen"));
    println(sp3.await);
    let gb: Boxed<String> = Boxed { value: string_from("gbox") };
    println(gb.keep(123).await);
    let mut reassigned = echo(string_from("first"));
    reassigned = echo(string_from("second"));
    println(reassigned.await);

    // Unawaited tasks must run their destructors and drop payloads/results.
    {
        let mut tasks = vec_new::<Task<String>>();
        tasks.push(echo(string_from("v1")));
        tasks.push(echo(string_from("v2")));
    }
    {
        let held: Boxed<Task<String>> = Boxed { value: echo(string_from("held")) };
    }
    {
        let t = make_item(7);
    }
    {
        let t = make_msg(string_from("msg-drop"));
    }
    {
        let t = make_task(string_from("nested-drop"));
    }
    {
        let t = spawn_echo(string_from("spawn-drop"));
    }
    {
        let t = make_item(9);
        cancel(t);
    }
    let mut i: i64 = 0;
    while i < 100 {
        let t = make_item(i);
        i += 1;
    }
    return 0;
}
