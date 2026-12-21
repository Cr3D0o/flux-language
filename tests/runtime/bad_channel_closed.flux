fn main() -> i32 {
    let ch = channel_new(4);
    channel_close(ch);
    channel_send(ch, 1);
    return 0;
}
