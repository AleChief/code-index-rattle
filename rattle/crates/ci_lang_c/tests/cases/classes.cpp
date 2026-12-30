#include <vector>
#include "a/b.hpp"

namespace outer::inner {

// Комментарий.
template <typename T, class U = std::vector<T>>
class Box : public Base<T>, private virtual Other {
public:
    Box() = default;
    explicit Box(int size) : Base<T>(size), data_(size) { fill(size); }
    ~Box() { release(); }
    // Док метода.
    virtual int size() const noexcept override { return count(data_); }
    static Box create(const T& value = T(), std::function<void(int)> cb = {});
    bool operator==(const Box& other) const { return same(other); }
    operator bool() const { return valid(); }
    template <class V> void put(V&& v) { store(std::forward<V>(v)); }
    struct Node { int key; Node* next; int depth() { return next ? next->depth() + 1 : 0; } };
    enum class Mode : unsigned { On = 1, Off = calc(2) };
private:
    U data_{init()};
    int limit = bound(3);
    friend class Friend;
};

template <typename T, class U>
Box<T, U> Box<T, U>::create(const T& value, std::function<void(int)> cb)
{
    auto sorted = sort(value, [&](int a, int b) { return less(a, b); });
    std::unique_ptr<Box> box = std::make_unique<Box>(1);
    box->put<int>(value.first().second);
    for (const auto& item : items(value)) { use(item); }
    if (auto found = find(value); found && check(found)) return Box{found};
    try { risky(); } catch (const std::exception& e) { log(e.what()); throw Error(e); }
    return static_cast<Box>(convert(value));
}

struct Point { int x = 0; int y = 0; };
union Value { int i; float f; };

int Counter::next() { return ++value_ + this->step() + global::offset(1); }

} // namespace

extern "C" {
int c_api(int a) { return outer::inner::run(a); }
}

std::string text() { return R"x(call( "not" ) {)x" + std::to_string(1'000); }

constexpr auto lambda = [](auto x) -> int { return twice(x); };
