fn main() -> i32 {
    let arr: [String; 2] = [string_from("hello"), string_from("world")];
    println(arr[0]);
    println(arr[1]);
    let a = string_from("alpha");
    let b = string_from("beta");
    let arr2 = [a, b];
    println(arr2[0].len());
    println(arr2[1]);
    let nums: [i64; 3] = [4; 3];
    println(nums[2]);
    return 0;
}
