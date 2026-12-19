cmake_minimum_required(VERSION 3.20)
project(mathrix_flint_bridge VERSION 0.2.0 LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)

# Discover FLINT 3 headers & shared library from FLINT_PREFIX, CONDA_PREFIX, or system paths.
set(FLINT_SEARCH_PREFIXES
    "$ENV{FLINT_PREFIX}"
    "$ENV{CONDA_PREFIX}"
    "$ENV{CONDA_PREFIX}/Library"
    "${CMAKE_SOURCE_DIR}/../../target/flint-win64"
    "${CMAKE_SOURCE_DIR}/../../target/flint-win64/Library"
)

find_path(FLINT_INCLUDE_DIR
    NAMES flint/flint.h flint/arb.h flint/qqbar.h
    HINTS ${FLINT_SEARCH_PREFIXES}
    PATH_SUFFIXES include
)

find_library(FLINT_LIBRARY
    NAMES flint libflint flint.dll
    HINTS ${FLINT_SEARCH_PREFIXES}
    PATH_SUFFIXES lib bin
)

if(NOT FLINT_INCLUDE_DIR OR NOT FLINT_LIBRARY)
    message(FATAL_ERROR
        "FLINT 3 headers or library not found. Run `tools/fetch_flint.ps1` (Windows) "
        "or install `libflint` via conda-forge / Homebrew / apt and set FLINT_PREFIX.")
endif()

add_library(mathrix_flint_bridge SHARED
    flint_bridge.c
    flint_bridge.h
)

target_include_directories(mathrix_flint_bridge PRIVATE "${FLINT_INCLUDE_DIR}")
target_link_libraries(mathrix_flint_bridge PRIVATE "${FLINT_LIBRARY}")

if(MSVC)
    target_compile_options(mathrix_flint_bridge PRIVATE /W4)
else()
    target_compile_options(mathrix_flint_bridge PRIVATE -Wall -Wextra -fvisibility=hidden)
endif()

set_target_properties(mathrix_flint_bridge PROPERTIES
    PREFIX ""
    OUTPUT_NAME "mathrix_flint_bridge"
)
