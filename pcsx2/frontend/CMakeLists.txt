add_executable(pcsx2-korogame Main.cpp)
target_include_directories(pcsx2-korogame PRIVATE "${CMAKE_BINARY_DIR}/common/include" "${CMAKE_SOURCE_DIR}/pcsx2")
target_link_libraries(pcsx2-korogame PRIVATE PCSX2_FLAGS PCSX2 wayland-client)
