fn main() -> i32 {
    // Scaled mean avoids overflow for finite values near the f64 limit.
    let huge: [f64; 2] = [1e308, 1e308];
    println(mean_f64(&huge));
    println(variance_f64(&huge));
    let neg: [f64; 2] = [-1e308, -1e308];
    println(mean_f64(&neg));
    // Shifted variance keeps the small spread at a large offset.
    let close: [f64; 2] = [10000000000000000.0, 10000000000000002.0];
    println(variance_f64(&close));
    println(stddev_f64(&close));
    // Mixed infinities follow IEEE mean rules.
    let z: f64 = 0.0;
    let inf: f64 = 1.0 / z;
    let both: [f64; 2] = [inf, -inf];
    let same: [f64; 2] = [inf, inf];
    println(mean_f64(&both) != mean_f64(&both));
    println(mean_f64(&same));
    return 0;
}
