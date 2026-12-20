comptime fn fact(n: i64) -> i64 {
    if n <= 1 {
        return 1;
    }
    return n * fact(n - 1);
}

const N: usize = 5;
const FACT5: i64 = fact(5);
const SCALE: i64 = 3 * 7;

fn main() -> i32 {
    let arr = [1, 2, 3, 4, 5];
    let mut total: i64 = 0;
    for i in 0..N {
        total += arr[i];
    }
    println(total);
    println(FACT5);
    println(SCALE);
    let rep: [i64; 4] = [7; 4];
    println(rep[3]);
    println(arr.len());
    return 0;
}
