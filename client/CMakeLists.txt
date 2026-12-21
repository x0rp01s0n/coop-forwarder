cmake_minimum_required(VERSION 3.16)
project(coopnet VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

add_library(coopnet STATIC
    src/coopnet_socket.c
    src/coopnet_proto.c
    src/coopnet_client.c
    src/coopnet_discovery.c
    src/coopnet_ed25519.c
    src/coopnet_dht.c
)

target_include_directories(coopnet PUBLIC
    ${CMAKE_CURRENT_SOURCE_DIR}/include
)

if(WIN32)
    target_link_libraries(coopnet PUBLIC ws2_32 winhttp)
endif()

if(MSVC)
    target_compile_definitions(coopnet PRIVATE _CRT_SECURE_NO_WARNINGS)
    target_compile_options(coopnet PRIVATE /W4)
else()
    target_compile_options(coopnet PRIVATE -Wall -Wextra -Wpedantic)
endif()

# Examples
add_executable(c_example examples/c_example.c)
target_link_libraries(c_example PRIVATE coopnet)

add_executable(cpp_example examples/cpp_example.cpp)
target_link_libraries(cpp_example PRIVATE coopnet)

# Tests
option(COOPNET_BUILD_TESTS "Build E2E tests" ON)
if(COOPNET_BUILD_TESTS)
    enable_testing()
    add_executable(coopnet_e2e_test tests/e2e_test.c)
    target_link_libraries(coopnet_e2e_test PRIVATE coopnet)
    target_compile_definitions(coopnet_e2e_test PRIVATE
        COOP_FORWARDER_BIN="${CMAKE_CURRENT_SOURCE_DIR}/../server/target/release/coop-forwarder"
    )
    add_test(NAME coopnet_e2e_test COMMAND coopnet_e2e_test)

    add_executable(coopnet_cpp_smoke tests/cpp_smoke_test.cpp)
    target_link_libraries(coopnet_cpp_smoke PRIVATE coopnet)
    target_compile_definitions(coopnet_cpp_smoke PRIVATE
        COOP_FORWARDER_BIN="${CMAKE_CURRENT_SOURCE_DIR}/../server/target/release/coop-forwarder"
    )
    add_test(NAME coopnet_cpp_smoke COMMAND coopnet_cpp_smoke)
endif()
