add_executable(rpcs3-korogame Main.cpp)
target_include_directories(rpcs3-korogame PRIVATE ${CMAKE_SOURCE_DIR}/rpcs3 ${CMAKE_SOURCE_DIR})
target_link_libraries(rpcs3-korogame PRIVATE rpcs3_lib rpcs3_ui rpcs3_emu 3rdparty::qt6 wayland-client)
