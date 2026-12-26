#pragma once
#define CAT2(a, b) a##b
#define CAT(a, b) CAT2(a, b)
#define TABLE(T) static void (*const table[])(T *)
