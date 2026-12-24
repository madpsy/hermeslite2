// The plans the receiver makes (js8_decoder.cpp's), as FFTW's wisdom: printed once at the build, by the same FFTW built
// the same way, and compiled into the module so that a browser needn't work them out (seconds each).
#include <cstdio>
#include <string>

#include <fftw3.h>

#include "js8_decoder.h"

extern std::string js8_wisdom_made;

int main() {
    skimmer::js8::Decoder d(31);
    std::printf("static const char JS8_WISDOM[] =\n");
    std::string line;
    for (const char c : js8_wisdom_made) {
        if (c == '\n') {
            std::printf("\"%s\\n\"\n", line.c_str());
            line.clear();
        } else {
            if (c == '"' || c == '\\') line += '\\';
            line += c;
        }
    }
    std::printf("\"%s\";\n", line.c_str());
}
