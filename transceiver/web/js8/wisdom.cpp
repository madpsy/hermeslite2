// The plans the receiver makes (js8_decoder.cpp's), as FFTW's wisdom, compiled into the module so that a browser needn't
// work them out. Run by build.sh, by FFTW built the same way: `wisdom SET` prints that of the submodes in SET, planned as
// JS8_PLANS says; `wisdom merge FILE…` those files' together.
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>

#include <fftw3.h>

#include "js8_decoder.h"

extern std::string js8_wisdom_made;

int main(int n, char** arg) {
    if (n > 1 && !std::strcmp(arg[1], "merge")) {
        for (int i = 2; i < n; ++i)
            if (!fftwf_import_wisdom_from_filename(arg[i])) return std::fprintf(stderr, "%s: not this FFTW's wisdom\n", arg[i]), 1;
        char* const all = fftwf_export_wisdom_to_string();
        std::fputs(all, stdout);
        std::free(all);
        return 0;
    }
    skimmer::js8::Decoder d(n > 1 ? std::atoi(arg[1]) : 31);
    std::fputs(js8_wisdom_made.c_str(), stdout);
}
