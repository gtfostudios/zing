---
name: cpp-standards
description: >-
  Modern C++20/23 RAII, CMake+Ninja, sccache/ccache, clang-tidy, sanitizer, and FFI safety rules.
  Trigger ONLY when writing, building, or reviewing C/C++ (`.c`, `.cpp`, `.h`, `CMakeLists.txt`); skip otherwise.
---

# `cpp-standards` — Modern C++20/23, CMake + Ninja & Memory Safety

**BLUF**: Enforce strict RAII ownership (zero raw owning `new`/`delete`), non-owning `std::span`/`std::string_view` views, cached `CMake + Ninja + sccache/ccache` builds, `-Wall -Wextra -Werror`, and `clang-tidy` + sanitizers.

## 1. Memory, Ownership & Boundary Rules (`IF / THEN`)

| Need | C++20/23 Standard | Forbidden |
| :--- | :--- | :--- |
| Heap ownership & Rule of Zero | Rule of Zero by default (compose RAII containers + `std::unique_ptr<T>` via `std::make_unique`); `std::shared_ptr` only for true shared lifetime; `explicit` single-arg constructors & `noexcept` moves | Raw `new` / `delete` / `malloc` / `free` or hand-rolled destructors without full Rule of Five |
| Non-owning views & lifetimes | Pass `std::span<const T>` and `std::string_view` **by value** for borrows; annotate member accessors returning views with `[[clang::lifetimebound]]` | Raw `(const T* ptr, size_t len)` pairs, returning `string_view`/`span` to local stack variables, binding views to temporaries (`"a" + std::string("b")`), holding spans across `vector::push_back` reallocation, or `strcpy`/`sprintf` |
| Error handling & headers | `std::expected<T, E>` (C++23) / `std::optional<T>` or internal C++ exceptions; `#pragma once` in headers | Uncaught exceptions crossing `extern "C"`, JNI, or plugin ABI boundaries; `using namespace std;` in header files |
| Concurrency | `std::jthread` (cooperative `stop_token`), `std::scoped_lock`, explicit `std::atomic` memory ordering; verify concurrent targets with `-fsanitize=thread` (`TSan`) | Detached raw `std::thread` without join/shutdown lifecycle or unsynchronized shared state |

## 2. Day-1 Build Cache & Compiler Flags
- **Always configure Ninja + Compiler Launcher + Compile DB**:
  ```bash
  cmake -B build -G Ninja \
    -DCMAKE_BUILD_TYPE=RelWithDebInfo \
    -DCMAKE_EXPORT_COMPILE_COMMANDS=ON \
    -DCMAKE_C_COMPILER_LAUNCHER=sccache \
    -DCMAKE_CXX_COMPILER_LAUNCHER=sccache
  cmake --build build --parallel
  ```
  *(Fall back to `ccache` if `sccache` is absent; **NEVER** `rm -rf build/` routinely.)*
- **Flags & Sanitizers**: Enable `-Wall -Wextra -Wpedantic -Wconversion -Werror` on project targets; run debug test suites with `-fsanitize=address,undefined` (`ASan`+`UBSan`).
- **Comments**: Document thread-affinity, lifetime/borrowing contracts on views/pointers, SIMD/VRAM alignment reasons, and `# 1.` / `// 1.` step landmarks in >40-line algorithms.

## 3. Verification Gate
```bash
cmake --build build --parallel && ctest --test-dir build --output-on-failure
# Static analysis: clang-tidy -p build <modified.cpp> (compile_commands.json) or cppcheck --enable=warning,performance,portability
```
