#include <cstdio>
#include <string>

int main() {
    const std::string part = "abcdefgh";
    const std::size_t n = 200000;
    std::string s;
    for (std::size_t i = 0; i < n; ++i) {
        s.append(part);
    }
    std::printf("%zu\n", s.size());
    return 0;
}
