set(RT "${CMAKE_CURRENT_LIST_DIR}/../../../runtime")
file(GLOB RUNTIME "${RT}/*.c")
idf_component_register(SRCS "app.c" "buses.c" ${RUNTIME}
    INCLUDE_DIRS "${RT}"
    PRIV_REQUIRES esp_timer esp_driver_gpio esp_driver_uart esp_driver_ledc esp_driver_rmt esp_driver_i2c esp_driver_spi esp_adc)
target_compile_definitions(${COMPONENT_LIB} PRIVATE CM_POOL=${CM_POOL_BYTES} CM_ROOTS=${CM_ROOT_COUNT})
if(NOT CMAKE_SCRIPT_MODE_FILE)
    set(APP_OBJECT "${CMAKE_BINARY_DIR}/candle_app.o")
    set_source_files_properties("${APP_OBJECT}" PROPERTIES EXTERNAL_OBJECT TRUE GENERATED TRUE)
    target_sources(${COMPONENT_LIB} PRIVATE "${APP_OBJECT}")
endif()

