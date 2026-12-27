# SDL's CMake project otherwise overrides Rust's /MT flag with /MD.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "Static CRT" FORCE)
if(CMAKE_SOURCE_DIR MATCHES "/SDL$")
  set(SDL_SHARED OFF CACHE BOOL "" FORCE)
  set(SDL_TEST_LIBRARY OFF CACHE BOOL "" FORCE)
endif()
