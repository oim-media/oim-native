# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

cmake_minimum_required(VERSION 3.18)
project(oim_native LANGUAGES C)

option(OIM_BUILD_SHARED "Link against shared liboim (DLL/SO/DYLIB) instead of static" ON)

set(OIM_CARGO_TARGET_DIR "${CMAKE_CURRENT_SOURCE_DIR}/target/release" CACHE PATH "Path to Cargo release output")

if(OIM_BUILD_SHARED)
    add_library(oim::oim SHARED IMPORTED GLOBAL)
    if(WIN32)
        set_target_properties(oim::oim PROPERTIES
            IMPORTED_LOCATION "${OIM_CARGO_TARGET_DIR}/oim.dll"
            IMPORTED_IMPLIB   "${OIM_CARGO_TARGET_DIR}/oim.dll.lib"
        )
    elseif(APPLE)
        set_target_properties(oim::oim PROPERTIES
            IMPORTED_LOCATION "${OIM_CARGO_TARGET_DIR}/liboim.dylib"
        )
    else()
        set_target_properties(oim::oim PROPERTIES
            IMPORTED_LOCATION "${OIM_CARGO_TARGET_DIR}/liboim.so"
        )
    endif()
else()
    add_library(oim::oim STATIC IMPORTED GLOBAL)
    if(WIN32)
        set_target_properties(oim::oim PROPERTIES
            IMPORTED_LOCATION "${OIM_CARGO_TARGET_DIR}/oim.lib"
        )
    else()
        set_target_properties(oim::oim PROPERTIES
            IMPORTED_LOCATION "${OIM_CARGO_TARGET_DIR}/liboim.a"
        )
    endif()
endif()

set_target_properties(oim::oim PROPERTIES
    INTERFACE_INCLUDE_DIRECTORIES "${CMAKE_CURRENT_SOURCE_DIR}/include"
)
