#pragma once
#include "rust/cxx.h"

namespace keychron {
struct Controller;
int run(Controller &controller, bool hidden, bool smoke, rust::Str version);
} // namespace keychron
