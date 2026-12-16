# whisper-stt-mt: the speech recogniser on several threads (threads.cpp; built by build.sh). The options are the receiver project's
# for its one-threaded build (its clients/electron/whisper/wasm/CMakeLists.txt), besides those for threads.
cmake_minimum_required(VERSION 3.14)
project(whisper_stt_mt CXX C)

set(RXPROJ "" CACHE PATH "the receiver project's clients/electron/whisper")
set(WHISPER_CPP_DIR "" CACHE PATH "whisper.cpp source tree")
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
# (ggml takes Emscripten's "x86" for an architecture it doesn't know, and builds without its WebAssembly SIMD)
set(CMAKE_SYSTEM_PROCESSOR wasm32)

foreach(o BUILD_SHARED_LIBS WHISPER_BUILD_EXAMPLES WHISPER_BUILD_TESTS WHISPER_BUILD_SERVER WHISPER_SDL2 WHISPER_CURL
          GGML_OPENMP GGML_NATIVE GGML_BACKEND_DL GGML_CCACHE)
  set(${o} OFF CACHE BOOL "" FORCE)
endforeach()
add_compile_options(-pthread)
add_subdirectory("${WHISPER_CPP_DIR}" whisper.cpp EXCLUDE_FROM_ALL)

add_executable(whisper-stt-mt threads.cpp ${RXPROJ}/wasm/whisper_wasm.cpp ${RXPROJ}/whisper_session.cpp ${RXPROJ}/whisper_core.cpp)
target_include_directories(whisper-stt-mt PRIVATE ${RXPROJ})
target_link_libraries(whisper-stt-mt PRIVATE whisper)
# (whisper_core.cpp uses std::strtoll without its header, which newer ones no longer bring in)
target_compile_options(whisper-stt-mt PRIVATE -msimd128 -include cstdlib)
target_link_options(whisper-stt-mt PRIVATE
  -O3 -msimd128 -pthread
  -Wl,--wrap=whisper_full -Wl,--wrap=ggml_graph_plan -Wl,--wrap=ggml_graph_compute
  -sPTHREAD_POOL_SIZE=Module.sttThreads-1
  -sPTHREAD_POOL_SIZE_STRICT=2
  -sMODULARIZE=1 -sEXPORT_NAME=WhisperStt -sENVIRONMENT=worker,node
  -sALLOW_MEMORY_GROWTH=1 -sINITIAL_MEMORY=64MB -sMAXIMUM_MEMORY=1GB -sSTACK_SIZE=5MB -sDEFAULT_PTHREAD_STACK_SIZE=2MB
  -Wno-pthreads-mem-growth
  # (its threads' workers load the script it's told: the page's worker, which it would take for it, isn't it)
  -sINCOMING_MODULE_JS_API=locateFile,mainScriptUrlOrBlob
  -sEXPORTED_FUNCTIONS=_malloc,_free,_stt_init,_stt_load_model,_stt_load_vad,_stt_multilingual,_stt_languages,_stt_start,_stt_audio,_stt_reset,_stt_stop,_stt_interim,_stt_version,_stt_threads
  -sEXPORTED_RUNTIME_METHODS=ccall,UTF8ToString,HEAPU8,HEAPF32
)
