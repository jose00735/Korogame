# The settings file is read and written by the same code as in eden-cli.
add_executable(eden-korogame Main.cpp ../src/yuzu_cmd/sdl_config.cpp)
target_include_directories(eden-korogame PRIVATE ../src ../src/yuzu_cmd)
target_link_libraries(eden-korogame PRIVATE common core input_common frontend_common video_core SDL2::SDL2 wayland-client ${PLATFORM_LIBRARIES} Threads::Threads)
if (ENABLE_OPENGL)
    target_link_libraries(eden-korogame PRIVATE glad)
endif()
target_compile_options(eden-korogame PRIVATE -fno-rtti -Wno-error -Wno-conversion -Wno-unused-variable -Wno-unused-parameter -Wno-missing-field-initializers)
