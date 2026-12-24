// std::sort and std::partial_sort in the order GNU's C++ library leaves equal elements in. C++ doesn't say what order
// that is, and Emscripten's library has another: where the decoder sorts by a key with ties and then uses the order
// (the LDPC decoder's most reliable pivots), the module would now and then differ from the x86-64 program. The same
// steps as GNU's: a heap, and quicksort by the median of three with an insertion sort at the end.
#ifndef FT2_GNU_ORDER_HPP
#define FT2_GNU_ORDER_HPP
#include <cstddef>
#include <utility>

namespace gnu_order {

template <class T, class Less>
void sift (T* a, std::ptrdiff_t hole, std::ptrdiff_t n, T v, Less less)
{
  std::ptrdiff_t const top = hole;
  std::ptrdiff_t child = hole;
  while (child < (n - 1) / 2)
    {
      child = 2 * (child + 1);
      if (less (a[child], a[child - 1])) --child;
      a[hole] = a[child];
      hole = child;
    }
  if (n % 2 == 0 && child == (n - 2) / 2)
    {
      child = 2 * (child + 1);
      a[hole] = a[child - 1];
      hole = child - 1;
    }
  for (std::ptrdiff_t up = (hole - 1) / 2; hole > top && less (a[up], v); up = (hole - 1) / 2)
    {
      a[hole] = a[up];
      hole = up;
    }
  a[hole] = v;
}

template <class T, class Less>
void partial_sort (T* first, T* middle, T* last, Less less)
{
  std::ptrdiff_t const n = middle - first;
  if (n > 1)
    for (std::ptrdiff_t i = (n - 2) / 2; i >= 0; --i) sift (first, i, n, first[i], less);
  for (T* p = middle; p < last; ++p)
    if (less (*p, *first))
      {
        T const v = *p;
        *p = *first;
        sift (first, 0, n, v, less);
      }
  for (std::ptrdiff_t m = n - 1; m > 0; --m)
    {
      T const v = first[m];
      first[m] = first[0];
      sift (first, 0, m, v, less);
    }
}

template <class T, class Less>
void insert (T* p, Less less)
{
  T const v = *p;
  for (; less (v, p[-1]); --p) *p = p[-1];
  *p = v;
}

template <class T, class Less>
void insertion_sort (T* first, T* last, Less less)
{
  if (first == last) return;
  for (T* p = first + 1; p != last; ++p)
    if (less (*p, *first))
      {
        T const v = *p;
        for (T* q = p; q != first; --q) *q = q[-1];
        *first = v;
      }
    else insert (p, less);
}

template <class T, class Less>
void quick (T* first, T* last, int depth, Less less)
{
  while (last - first > 16)
    {
      if (depth-- == 0) return partial_sort (first, last, last, less);
      T* const a = first + 1;
      T* const b = first + (last - first) / 2;
      T* const c = last - 1;
      T* const median = less (*a, *b) ? (less (*b, *c) ? b : less (*a, *c) ? c : a)
                                      : (less (*a, *c) ? a : less (*b, *c) ? c : b);
      std::swap (*first, *median);
      T* lo = first + 1;
      T* hi = last;
      for (;;)
        {
          while (less (*lo, *first)) ++lo;
          --hi;
          while (less (*first, *hi)) --hi;
          if (!(lo < hi)) break;
          std::swap (*lo, *hi);
          ++lo;
        }
      quick (lo, last, depth, less);
      last = lo;
    }
}

template <class T, class Less>
void sort (T* first, T* last, Less less)
{
  if (first == last) return;
  int depth = 0;
  for (std::ptrdiff_t n = last - first; n > 1; n >>= 1) depth += 2;
  quick (first, last, depth, less);
  if (last - first <= 16) return insertion_sort (first, last, less);
  insertion_sort (first, first + 16, less);
  for (T* p = first + 16; p != last; ++p) insert (p, less);
}

}
#endif
