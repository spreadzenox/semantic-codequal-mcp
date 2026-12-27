#include <vector>
#include "shape.hpp"

using namespace std;
using std::cout;
using Alias = std::map<int, std::vector<double>>;
namespace fs = std::filesystem;
static_assert(sizeof(int) == 4, "int");

namespace app::core {
namespace {
int hidden = 1;
}

template <typename T, int N = 3>
class Shape : public Base<T>, private virtual Other {
    Q_OBJECT
    int secret = 0;

public:
    explicit Shape(int a, T *b = nullptr) : Base<T>(a), secret(a), sides_{1, 2} { init(); }
    Shape(const Shape &) = delete;
    Shape &operator=(Shape &&other) noexcept = default;
    virtual ~Shape() {}
    virtual double area() const = 0;
    static Shape make() { return Shape(1); }
    operator bool() const { return secret != 0; }
    T operator[](size_t i) const override { return this->data[i]; }
    bool operator<(const Shape &o) const { return secret < o.secret; }
    template <class U> auto cast() const -> U { return static_cast<U>(secret); }
    friend class Printer;
    friend std::ostream &operator<<(std::ostream &os, const Shape &s) { return os << s.secret; }
    int bits : 4;
    [[nodiscard]] int size() const;
    enum class Kind : unsigned char { A, B = 2 };

protected:
    std::array<int, N> sides_;
};

template <> struct Trait<int> { static constexpr bool value = true; };
template class Shape<int>;
}

template <typename T>
concept Addable = requires(T a, T b) {
    a + b;
    typename T::value_type;
    { a.size() } -> std::same_as<int>;
};

template <typename... Args>
auto sum(Args &&...args) {
    log((... , std::forward<Args>(args)));
    return (args + ... + 0);
}

app::Shape::Shape(int a) try : secret(a) { } catch (...) { throw; }
int app::Shape::size() const { return ::global + secret; }

FOO_API void exported(int x) FOO_NOEXCEPT;

TEST_CASE("a name", "[tag]") {
    SECTION("inner") {
        REQUIRE(1 == 1);
    }
}

Task<int> flow(std::vector<int> &xs, std::unique_ptr<Shape> p) {
    std::lock_guard<std::mutex> guard(mutex);
    std::vector<int> v{1, 2, 3}, w(10, 0);
    int y(5), z{6};
    auto [a, b] = pair();
    for (const auto &[k, value] : table) use(k, value);
    for (auto x : {1, 2, 3}) { total += x; }
    if (auto it = xs.find(3); it != xs.end()) { erase(it); }
    if (int n = count()) return n;
    switch (int c = next(); c) { case 1: break; default: throw std::runtime_error("bad"); }
    auto fn = [&, y, q = std::move(p)](int i) mutable -> int { return i + y; };
    std::sort(xs.begin(), xs.end(), [](auto l, auto r) { return l < r; });
    auto *raw = new Shape<int>(1, nullptr);
    int *many = new int[10];
    auto placed = new (buffer) Point{1, 2};
    delete raw;
    delete[] many;
    try {
        risky<int>(p->template get<0>());
    } catch (const std::exception &e) {
        cerr << e.what();
    } catch (...) {
        throw;
    }
    auto s = R"(raw "text")" "more" + 10ms + "x"s;
    int big = 1'000'000 + 0b101 + 017 + int(2.5);
    x = a <=> b;
    y = a and not b or c;
    int Shape::*member = &Shape::bits;
    y = obj.*member + ptr->*member;
    Point pt{.x = 1, .y = 2};
    std::function<int(int)> f = &app::Shape::size;
    decltype(y) other = y;
    co_await task();
    co_yield 1;
    co_return y;
}
