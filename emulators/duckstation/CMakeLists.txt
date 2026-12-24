add_executable(duckstation-korogame Main.cpp)
target_link_libraries(duckstation-korogame PRIVATE core common util scmversion wayland-client SDL2::SDL2)
