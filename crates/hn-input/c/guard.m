// The one thing here that Rust cannot do: catch an Objective-C exception. Core Haptics raises one when an engine stops
// between our look at it and our call, which happens when a controller is unplugged while it rumbles.
#include <stdbool.h>

// Calls f, and says whether it came back. A Rust panic is no Objective-C object, so it passes through.
bool hn_input_try(void (*f)(void *), void *context) {
  @try {
    f(context);
    return true;
  } @catch (id exception) {
    return false;
  }
}
