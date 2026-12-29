cmake_minimum_required(VERSION 3.24)
project(wireloom-ui-qt6 VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 REQUIRED COMPONENTS Core Gui Quick QuickControls2)
if(UNIX AND NOT APPLE)
    find_package(Qt6 REQUIRED COMPONENTS DBus)
endif()
qt_standard_project_setup(REQUIRES 6.5)

find_package(Protobuf CONFIG QUIET)
if(NOT Protobuf_FOUND)
    find_package(Protobuf REQUIRED)
endif()

if(TARGET protobuf::protoc)
    set(WIRELOOM_PROTOC "$<TARGET_FILE:protobuf::protoc>")
else()
    set(WIRELOOM_PROTOC "${Protobuf_PROTOC_EXECUTABLE}")
endif()

set(WIRELOOM_PROTO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../proto")
set(WIRELOOM_PROTO_OUT "${CMAKE_CURRENT_BINARY_DIR}/generated_proto")
file(MAKE_DIRECTORY "${WIRELOOM_PROTO_OUT}")

set(IPC_PROTOS
    ipc/v1/envelope.proto
    ipc/v1/network.proto
    ipc/v1/chat.proto
    ipc/v1/storage.proto
    ipc/v1/media.proto
    ipc/v1/forza.proto
    ipc/v1/games.proto
)

set(GENERATED_PROTO_SRCS)
set(GENERATED_PROTO_HDRS)
foreach(REL_PROTO ${IPC_PROTOS})
    get_filename_component(DIR_PART "${REL_PROTO}" DIRECTORY)
    get_filename_component(NAME_WE "${REL_PROTO}" NAME_WE)
    set(OUT_CC "${WIRELOOM_PROTO_OUT}/${DIR_PART}/${NAME_WE}.pb.cc")
    set(OUT_H  "${WIRELOOM_PROTO_OUT}/${DIR_PART}/${NAME_WE}.pb.h")
    list(APPEND GENERATED_PROTO_SRCS "${OUT_CC}")
    list(APPEND GENERATED_PROTO_HDRS "${OUT_H}")
    add_custom_command(
        OUTPUT "${OUT_CC}" "${OUT_H}"
        COMMAND "${WIRELOOM_PROTOC}"
            --cpp_out="${WIRELOOM_PROTO_OUT}"
            -I "${WIRELOOM_PROTO_ROOT}"
            "${WIRELOOM_PROTO_ROOT}/${REL_PROTO}"
        DEPENDS "${WIRELOOM_PROTO_ROOT}/${REL_PROTO}"
        COMMENT "Generating C++ Protobuf for ${REL_PROTO}"
    )
endforeach()

qt_add_executable(wireloom-ui-qt6
    src/main.cpp
    src/unix_domain_channel.h
    src/unix_domain_channel.cpp
    src/wireloom_bridge.h
    src/wireloom_bridge.cpp
    src/forza_shm_reader.h
    src/forza_item.h
    src/forza_item.cpp
    ${GENERATED_PROTO_SRCS}
    ${GENERATED_PROTO_HDRS}
)

qt_add_qml_module(wireloom-ui-qt6
    URI WireLoom
    VERSION 1.0
    QML_FILES
        qml/Main.qml
        qml/GamesWorkspace.qml
)

set(WIRELOOM_BUILD_VERSION "${PROJECT_VERSION}" CACHE STRING "WireLoom package build version")
set(WIRELOOM_GIT_SHA "dev" CACHE STRING "WireLoom git short commit hash")

target_compile_definitions(wireloom-ui-qt6 PRIVATE
    WIRELOOM_BUILD_VERSION="${WIRELOOM_BUILD_VERSION}"
    WIRELOOM_GIT_SHA="${WIRELOOM_GIT_SHA}"
)

target_include_directories(wireloom-ui-qt6 PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/src"
    "${WIRELOOM_PROTO_OUT}"
)

target_link_libraries(wireloom-ui-qt6 PRIVATE
    Qt6::Core
    Qt6::Gui
    Qt6::Quick
    Qt6::QuickControls2
    protobuf::libprotobuf
)

if(UNIX AND NOT APPLE)
    target_link_libraries(wireloom-ui-qt6 PRIVATE Qt6::DBus)
endif()

if(WIN32)
    target_link_libraries(wireloom-ui-qt6 PRIVATE ws2_32 shell32)
endif()
