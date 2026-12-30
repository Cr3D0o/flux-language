fn main() -> i32 {
    let mut a = string_from("first");
    let b = string_from("second");
    let s = format("{}-{}", a, { a.push_str("-MUTATED-LONG-VALUE-1234567890"); b });
    println(s);

    let mut fmt = string_from("[{}]");
    let s2 = format(fmt, { fmt.push_str("-CHANGED-FORMAT-1234567890"); 42 });
    println(s2);

    let mut name = string_from("FLUX_IO_ARG_ORDER_SHOULD_NOT_EXIST");
    let d = env_or(name, { name.push_str("-CHANGED-LONG-NAME"); "fallback" });
    println(d);

    let mut envname = string_from("FLUX_IO_ARG_ORDER_SET");
    let ok = set_env(envname, { envname.push_str("-CHANGED"); "value" });
    println(ok);
    println(env_var("FLUX_IO_ARG_ORDER_SET"));
    println(env_has("FLUX_IO_ARG_ORDER_SET-CHANGED"));

    let dir = env_var("FLUX_TEST_DIR");
    let mut path = format("{}/arg_order.txt", dir);
    write_file(path, { path.push_str("-CHANGED"); "payload" });
    println(read_file(format("{}/arg_order.txt", dir)));
    0
}
