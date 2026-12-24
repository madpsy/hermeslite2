// The little of Qt's text and container classes that the FT2 sources use, so that they can be
// compiled as they are, without Qt. One byte a character (Latin-1): every text here is a callsign,
// a grid or a message in the protocol's own 42 characters.
#ifndef FT2_QT_HPP
#define FT2_QT_HPP

#include <algorithm>
#include <cctype>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include <regex>
#include <string>
#include <utility>
#include <vector>

using qint8 = std::int8_t;
using quint8 = std::uint8_t;
using qint16 = std::int16_t;
using quint16 = std::uint16_t;
using qint32 = std::int32_t;
using quint32 = std::uint32_t;
using qint64 = std::int64_t;
using quint64 = std::uint64_t;
using qsizetype = std::ptrdiff_t;
using uint = unsigned int;

template <typename T> constexpr T const& qMin (T const& a, T const& b) { return a < b ? a : b; }
template <typename T> constexpr T const& qMax (T const& a, T const& b) { return a < b ? b : a; }
template <typename T> constexpr T const& qBound (T const& lo, T const& v, T const& hi) { return qMax (lo, qMin (hi, v)); }
template <typename T> constexpr T qAbs (T const& v) { return v < 0 ? -v : v; }
inline int qRound (double v) { return v >= 0.0 ? int (v + 0.5) : int (v - 0.5); }

#define Q_UNUSED(x) (void) (x)
#define QStringLiteral(s) (QString (s))
#define QByteArrayLiteral(s) (QByteArray (s, int (sizeof (s) - 1)))

namespace Qt
{
enum SplitBehavior { KeepEmptyParts, SkipEmptyParts };
enum CaseSensitivity { CaseInsensitive, CaseSensitive };
}

class QLatin1Char
{
public:
  constexpr explicit QLatin1Char (char c) : m_c (c) {}
  constexpr char toLatin1 () const { return m_c; }
  constexpr unsigned short unicode () const { return static_cast<unsigned char> (m_c); }
private:
  char m_c;
};

class QLatin1String
{
public:
  constexpr explicit QLatin1String (char const* s) : m_s (s) {}
  char const* data () const { return m_s; }
private:
  char const* m_s;
};

class QChar
{
public:
  constexpr QChar () : m_c (0) {}
  constexpr QChar (QLatin1Char c) : m_c (c.unicode ()) {}
  constexpr QChar (int c) : m_c (static_cast<unsigned char> (c)) {}
  constexpr QChar (char c) : m_c (static_cast<unsigned char> (c)) {}
  QChar (QChar const&) = default;
  QChar& operator= (QChar const&) & = default; // (never to a copy that is thrown away)
  constexpr unsigned short unicode () const { return m_c; }
  constexpr char toLatin1 () const { return static_cast<char> (m_c); }
  constexpr bool isNull () const { return m_c == 0; }
  constexpr bool isDigit () const { return m_c >= '0' && m_c <= '9'; }
  constexpr bool isLetter () const { return (m_c >= 'A' && m_c <= 'Z') || (m_c >= 'a' && m_c <= 'z'); }
  constexpr bool isLetterOrNumber () const { return isDigit () || isLetter (); }
  constexpr bool isSpace () const { return m_c == ' ' || (m_c >= 9 && m_c <= 13) || m_c == 0x85 || m_c == 0xa0; }
  QChar toUpper () const { return QChar (m_c >= 'a' && m_c <= 'z' ? m_c - 32 : int (m_c)); }
  friend constexpr bool operator== (QChar a, QChar b) { return a.m_c == b.m_c; }
  friend constexpr bool operator!= (QChar a, QChar b) { return a.m_c != b.m_c; }
  friend constexpr bool operator< (QChar a, QChar b) { return a.m_c < b.m_c; }
  friend constexpr bool operator> (QChar a, QChar b) { return a.m_c > b.m_c; }
  friend constexpr bool operator<= (QChar a, QChar b) { return a.m_c <= b.m_c; }
  friend constexpr bool operator>= (QChar a, QChar b) { return a.m_c >= b.m_c; }
private:
  unsigned char m_c;
};

static_assert (sizeof (QChar) == 1, "QString gives its bytes as QChar");

template <typename T> class QVector
{
public:
  using value_type = T;
  using iterator = typename std::vector<T>::iterator;
  using const_iterator = typename std::vector<T>::const_iterator;
  QVector () = default;
  explicit QVector (int n) : m_v (size_t (n)) {}
  QVector (int n, T const& v) : m_v (size_t (n), v) {}
  QVector (std::initializer_list<T> l) : m_v (l) {}
  template <typename It, typename = typename std::iterator_traits<It>::iterator_category>
  QVector (It a, It b) : m_v (a, b) {}
  int size () const { return int (m_v.size ()); }
  int length () const { return size (); }
  int count () const { return size (); }
  bool isEmpty () const { return m_v.empty (); }
  bool empty () const { return m_v.empty (); }
  void reserve (int n) { m_v.reserve (size_t (n)); }
  void resize (int n) { m_v.resize (size_t (n)); }
  void clear () { m_v.clear (); }
  QVector& fill (T const& v, int n = -1) { if (n >= 0) m_v.resize (size_t (n)); std::fill (m_v.begin (), m_v.end (), v); return *this; }
  T* data () { return m_v.data (); }
  T const* data () const { return m_v.data (); }
  T const* constData () const { return m_v.data (); }
  T const& at (int i) const { return m_v[size_t (i)]; }
  T& operator[] (int i) { return m_v[size_t (i)]; }
  T const& operator[] (int i) const { return m_v[size_t (i)]; }
  T value (int i, T const& d = T ()) const { return i >= 0 && i < size () ? m_v[size_t (i)] : d; }
  T& front () { return m_v.front (); }
  T const& front () const { return m_v.front (); }
  T& back () { return m_v.back (); }
  T const& back () const { return m_v.back (); }
  T& first () { return m_v.front (); }
  T const& first () const { return m_v.front (); }
  T& last () { return m_v.back (); }
  T const& last () const { return m_v.back (); }
  void append (T const& v) { m_v.push_back (v); }
  void append (QVector const& o) { m_v.insert (m_v.end (), o.m_v.begin (), o.m_v.end ()); }
  void push_back (T const& v) { m_v.push_back (v); }
  void prepend (T const& v) { m_v.insert (m_v.begin (), v); }
  void insert (int i, T const& v) { m_v.insert (m_v.begin () + i, v); }
  void removeFirst () { m_v.erase (m_v.begin ()); }
  void removeLast () { m_v.pop_back (); }
  void removeAt (int i) { m_v.erase (m_v.begin () + i); }
  int removeAll (T const& v)
  {
    auto const it = std::remove (m_v.begin (), m_v.end (), T (v));
    int const n = int (m_v.end () - it);
    m_v.erase (it, m_v.end ());
    return n;
  }
  T takeFirst () { T v = m_v.front (); removeFirst (); return v; }
  iterator erase (iterator a, iterator b) { return m_v.erase (a, b); }
  QVector mid (int i, int n = -1) const
  {
    QVector o;
    int const end = n < 0 ? size () : std::min (size (), i + n);
    for (int k = std::max (0, i); k < end; ++k) o.push_back (at (k));
    return o;
  }
  bool contains (T const& v) const { return std::find (m_v.begin (), m_v.end (), v) != m_v.end (); }
  int indexOf (T const& v) const
  {
    auto const it = std::find (m_v.begin (), m_v.end (), v);
    return it == m_v.end () ? -1 : int (it - m_v.begin ());
  }
  QVector& operator<< (T const& v) { m_v.push_back (v); return *this; }
  QVector& operator+= (QVector const& o) { append (o); return *this; }
  iterator begin () { return m_v.begin (); }
  iterator end () { return m_v.end (); }
  const_iterator begin () const { return m_v.begin (); }
  const_iterator end () const { return m_v.end (); }
  const_iterator cbegin () const { return m_v.begin (); }
  const_iterator cend () const { return m_v.end (); }
  const_iterator constBegin () const { return m_v.begin (); }
  const_iterator constEnd () const { return m_v.end (); }
  friend bool operator== (QVector const& a, QVector const& b) { return a.m_v == b.m_v; }
  friend bool operator!= (QVector const& a, QVector const& b) { return a.m_v != b.m_v; }
protected:
  std::vector<T> m_v;
};

inline std::string ft2_qt_real (double v, char f, int prec)
{
  char const fmt[] = {'%', '.', '*', f, 0};
  char b[400];
  std::snprintf (b, sizeof b, fmt, prec, v);
  return b;
}

// What QByteArray and QString have in common; S is the class itself, C the character it gives.
template <typename S, typename C> class Ft2Text
{
public:
  using iterator = std::string::iterator;
  int size () const { return int (m_s.size ()); }
  int length () const { return size (); }
  bool isEmpty () const { return m_s.empty (); }
  bool isNull () const { return m_s.empty (); }
  void clear () { m_s.clear (); }
  void chop (int n) { m_s.resize (size_t (std::max (0, size () - std::max (0, n)))); }
  void truncate (int n) { if (n < size ()) m_s.resize (size_t (std::max (0, n))); }
  void reserve (int n) { m_s.reserve (size_t (n)); }
  C at (int i) const { return C (m_s[size_t (i)]); }
  C front () const { return C (m_s.front ()); }
  C back () const { return C (m_s.back ()); }
  // Qt: a negative count, or one past the end, means the whole text.
  S left (int n) const { return n < 0 || n >= size () ? S::own (m_s) : S::own (m_s.substr (0, size_t (n))); }
  S right (int n) const { return n < 0 || n >= size () ? S::own (m_s) : S::own (m_s.substr (size_t (size () - n))); }
  S mid (int i, int n = -1) const
  {
    if (i > size ()) return S {};
    if (i < 0)
      {
        if (n < 0 || n + i >= size ()) return S::own (m_s);
        if (n + i <= 0) return S {};
        n += i;
        i = 0;
      }
    return S::own (n < 0 ? m_s.substr (size_t (i)) : m_s.substr (size_t (i), size_t (n)));
  }
  S trimmed () const
  {
    size_t a = 0, b = m_s.size ();
    while (a < b && QChar (m_s[a]).isSpace ()) ++a;
    while (b > a && QChar (m_s[b - 1]).isSpace ()) --b;
    return S::own (m_s.substr (a, b - a));
  }
  S simplified () const
  {
    std::string o;
    for (char const c : m_s)
      {
        if (!QChar (c).isSpace ()) o += c;
        else if (!o.empty () && o.back () != ' ') o += ' ';
      }
    if (!o.empty () && o.back () == ' ') o.pop_back ();
    return S::own (o);
  }
  S toUpper () const
  {
    std::string o = m_s;
    for (char& c : o) if (c >= 'a' && c <= 'z') c = char (c - 32);
    return S::own (o);
  }
  S leftJustified (int n, C f = C (' '), bool cut = false) const
  {
    std::string o = m_s;
    if (size () < n || cut) o.resize (size_t (std::max (0, n)), raw (f));
    return S::own (o);
  }
  S rightJustified (int n, C f = C (' ')) const
  {
    return size () >= n ? S::own (m_s) : S::own (std::string (size_t (n - size ()), raw (f)) + m_s);
  }
  S& remove (int i, int n)
  {
    if (i >= 0 && i < size () && n > 0) m_s.erase (size_t (i), size_t (n));
    return self ();
  }
  int toInt (bool* ok = nullptr) const
  {
    // As Qt: spaces around it, a sign and digits, nothing else.
    std::string const t = std::string (trimmed ().m_s);
    size_t i = 0;
    if (i < t.size () && (t[i] == '+' || t[i] == '-')) ++i;
    bool good = i < t.size ();
    long long v = 0;
    for (; good && i < t.size (); ++i)
      {
        good = t[i] >= '0' && t[i] <= '9';
        v = v * 10 + (t[i] - '0');
        if (v > 2147483648LL) good = false;
      }
    if (!t.empty () && t[0] == '-') v = -v;
    if (v > 2147483647LL) good = false;
    if (ok) *ok = good;
    return good ? int (v) : 0;
  }
  std::string toStdString () const { return m_s; }
  std::string const& raw () const { return m_s; }
  friend bool operator== (S const& a, S const& b) { return a.m_s == b.m_s; }
  friend bool operator!= (S const& a, S const& b) { return a.m_s != b.m_s; }
  friend bool operator< (S const& a, S const& b) { return a.m_s < b.m_s; }
protected:
  static char raw (char c) { return c; }
  static char raw (QChar c) { return c.toLatin1 (); }
  S& self () { return static_cast<S&> (*this); }
  std::string m_s;
  template <typename, typename> friend class Ft2Text;
};

class QByteArray : public Ft2Text<QByteArray, char>
{
public:
  QByteArray () = default;
  QByteArray (char const* s, int n = -1) { if (s) m_s = n < 0 ? std::string (s) : std::string (s, size_t (n)); }
  QByteArray (int n, char c) : QByteArray () { m_s.assign (size_t (std::max (0, n)), c); }
  static QByteArray own (std::string s) { QByteArray b; b.m_s = std::move (s); return b; }
  static QByteArray number (int v) { return own (std::to_string (v)); }
  static QByteArray number (double v, char f = 'g', int prec = 6) { return own (ft2_qt_real (v, f, prec)); }
  static QByteArray fromStdString (std::string const& s) { return own (s); }
  char* data () { return m_s.data (); }
  char const* data () const { return m_s.data (); }
  char const* constData () const { return m_s.data (); }
  char& operator[] (int i) { return m_s[size_t (i)]; }
  char operator[] (int i) const { return m_s[size_t (i)]; }
  void resize (int n) { m_s.resize (size_t (n)); }
  QByteArray& fill (char c, int n = -1) { m_s.assign (size_t (n < 0 ? size () : n), c); return *this; }
  QByteArray& append (QByteArray const& o) { m_s += o.m_s; return *this; }
  QByteArray& append (char const* s) { m_s += s; return *this; }
  QByteArray& append (char c) { m_s += c; return *this; }
  QByteArray& append (int n, char c) { m_s.append (size_t (n), c); return *this; }
  QByteArray& prepend (char c) { m_s.insert (m_s.begin (), c); return *this; }
  void push_back (char c) { m_s += c; }
  QByteArray& operator+= (QByteArray const& o) { return append (o); }
  QByteArray& operator+= (char c) { return append (c); }
  bool startsWith (char c) const { return !m_s.empty () && m_s.front () == c; }
  bool startsWith (QByteArray const& o) const { return m_s.compare (0, o.m_s.size (), o.m_s) == 0; }
  bool endsWith (char c) const { return !m_s.empty () && m_s.back () == c; }
  bool contains (char c) const { return m_s.find (c) != std::string::npos; }
  bool contains (QByteArray const& o) const { return m_s.find (o.m_s) != std::string::npos; }
  int indexOf (char c, int from = 0) const { auto const p = m_s.find (c, size_t (from)); return p == std::string::npos ? -1 : int (p); }
  int indexOf (QByteArray const& o, int from = 0) const { auto const p = m_s.find (o.m_s, size_t (from)); return p == std::string::npos ? -1 : int (p); }
  int count (char c) const { return int (std::count (m_s.begin (), m_s.end (), c)); }
  iterator begin () { return m_s.begin (); }
  iterator end () { return m_s.end (); }
  std::string::const_iterator begin () const { return m_s.begin (); }
  std::string::const_iterator end () const { return m_s.end (); }
  std::string::const_iterator cbegin () const { return m_s.begin (); }
  std::string::const_iterator cend () const { return m_s.end (); }
  friend QByteArray operator+ (QByteArray a, QByteArray const& b) { return a.append (b); }
  friend QByteArray operator+ (QByteArray a, char const* b) { return a.append (b); }
  friend QByteArray operator+ (QByteArray a, char b) { return a.append (b); }
};

class QByteArrayList : public QVector<QByteArray>
{
public:
  using QVector<QByteArray>::QVector;
  QByteArray join (char sep) const { return join (QByteArray (1, sep)); }
  QByteArray join (QByteArray const& sep = QByteArray ()) const
  {
    QByteArray o;
    for (int i = 0; i < size (); ++i) { if (i) o += sep; o += at (i); }
    return o;
  }
};

class QStringList;
class QRegularExpression;

class QString : public Ft2Text<QString, QChar>
{
public:
  QString () = default;
  QString (char const* s) { if (s) m_s = s; }
  QString (QLatin1String s) : QString (s.data ()) {}
  QString (QChar c) { m_s = c.toLatin1 (); }
  QString (QLatin1Char c) { m_s = c.toLatin1 (); }
  QString (int n, QChar c) { m_s.assign (size_t (std::max (0, n)), c.toLatin1 ()); }
  static QString own (std::string s) { QString q; q.m_s = std::move (s); return q; }
  static QString fromLatin1 (char const* s, int n = -1) { return own (!s ? std::string {} : n < 0 ? std::string (s) : std::string (s, size_t (n))); }
  static QString fromLatin1 (QByteArray const& b) { return own (b.raw ()); }
  static QString fromUtf8 (char const* s, int n = -1) { return fromLatin1 (s, n); }
  static QString fromUtf8 (QByteArray const& b) { return own (b.raw ()); }
  static QString fromStdString (std::string const& s) { return own (s); }
  static QString number (int v) { return own (std::to_string (v)); }
  QByteArray toLatin1 () const { return QByteArray::own (m_s); }
  QByteArray toUtf8 () const { return QByteArray::own (m_s); }
  QChar operator[] (int i) const { return QChar (m_s[size_t (i)]); }
  // The character in the text itself, to be written to (a QChar is that one byte).
  QChar& operator[] (int i) { return reinterpret_cast<QChar&> (m_s[size_t (i)]); }

  // Iteration gives QChar values.
  class It
  {
  public:
    using iterator_category = std::random_access_iterator_tag;
    using value_type = QChar;
    using difference_type = std::ptrdiff_t;
    using pointer = QChar const*;
    using reference = QChar;
    explicit It (char const* p) : m_p (p) {}
    QChar operator* () const { return QChar (*m_p); }
    It& operator++ () { ++m_p; return *this; }
    It operator++ (int) { It const t = *this; ++m_p; return t; }
    It& operator-- () { --m_p; return *this; }
    It operator+ (difference_type n) const { return It (m_p + n); }
    difference_type operator- (It const& o) const { return m_p - o.m_p; }
    bool operator== (It const& o) const { return m_p == o.m_p; }
    bool operator!= (It const& o) const { return m_p != o.m_p; }
  private:
    char const* m_p;
  };
  It begin () const { return It (m_s.data ()); }
  It end () const { return It (m_s.data () + m_s.size ()); }
  It cbegin () const { return begin (); }
  It cend () const { return end (); }

  QString& append (QString const& o) { m_s += o.m_s; return *this; }
  QString& prepend (QString const& o) { m_s.insert (0, o.m_s); return *this; }
  QString& operator+= (QString const& o) { return append (o); }
  QString& operator+= (char c) { m_s += c; return *this; }
  QString& operator+= (QChar c) { m_s += c.toLatin1 (); return *this; }
  bool startsWith (QString const& o) const { return m_s.compare (0, o.m_s.size (), o.m_s) == 0; }
  bool endsWith (QString const& o) const
  {
    return m_s.size () >= o.m_s.size () && m_s.compare (m_s.size () - o.m_s.size (), o.m_s.size (), o.m_s) == 0;
  }
  bool contains (QString const& o) const { return m_s.find (o.m_s) != std::string::npos; }
  bool contains (QRegularExpression const& re) const;
  int indexOf (char c) const { return indexOf (QString (QChar (c))); }
  int indexOf (QString const& o, int from = 0) const { auto const p = m_s.find (o.m_s, size_t (from)); return p == std::string::npos ? -1 : int (p); }
  int lastIndexOf (QString const& o) const { auto const p = m_s.rfind (o.m_s); return p == std::string::npos ? -1 : int (p); }
  int count (QString const& o) const
  {
    int n = 0;
    for (size_t p = m_s.find (o.m_s); p != std::string::npos; p = m_s.find (o.m_s, p + 1)) ++n;
    return n;
  }
  QString& replace (int i, int n, QString const& o) { m_s.replace (size_t (i), size_t (n), o.m_s); return *this; }
  inline QStringList split (QLatin1Char sep, Qt::SplitBehavior b = Qt::KeepEmptyParts) const;
  inline QStringList split (QRegularExpression const& sep, Qt::SplitBehavior b = Qt::KeepEmptyParts) const;

  // Qt's own rule: the lowest %n left in the text is replaced, everywhere. The form with several texts
  // replaces them all at once, so that a % inside one of them stays.
  QString arg (QString const& a, int width = 0, QChar fill = QChar (' ')) const { return put ({pad (a.m_s, width, fill)}); }
  QString arg (int v, int width = 0, int base = 10, QChar fill = QChar (' ')) const
  {
    return v < 0 && base == 10 ? put ({number (std::to_string (-(long long) v), true, width, fill)})
                               : arg (static_cast<unsigned int> (v), width, base, fill);
  }
  QString arg (unsigned int v, int width = 0, int base = 10, QChar fill = QChar (' ')) const
  {
    std::string d;
    do { d.insert (d.begin (), "0123456789abcdefghijklmnopqrstuvwxyz"[v % unsigned (base)]); v /= unsigned (base); } while (v);
    return put ({number (d, false, width, fill)});
  }
  QString arg (double v, int width, char f, int prec, QChar fill = QChar (' ')) const
  {
    std::string const d = ft2_qt_real (v, f, prec);
    return put ({d[0] == '-' ? number (d.substr (1), true, width, fill) : number (d, false, width, fill)});
  }
  template <typename... A> QString arg (QString const& a, QString const& b, A const&... more) const
  {
    return put ({a.m_s, b.m_s, QString (more).m_s...});
  }
  friend bool operator== (QString const& a, char const* b) { return a.m_s == b; }
  friend bool operator!= (QString const& a, char const* b) { return a.m_s != b; }
  friend bool operator== (QString const& a, QLatin1String b) { return a.m_s == b.data (); }
  friend bool operator!= (QString const& a, QLatin1String b) { return a.m_s != b.data (); }
  friend QString operator+ (QString a, QString const& b) { return a.append (b); }
private:
  static std::string pad (std::string s, int width, QChar fill)
  {
    size_t const w = size_t (std::abs (width));
    if (s.size () < w) s.insert (width > 0 ? 0 : s.size (), w - s.size (), fill.toLatin1 ());
    return s;
  }
  // A number padded with zeros has its sign before them.
  static std::string number (std::string const& digits, bool minus, int width, QChar fill)
  {
    if (!minus) return pad (digits, width, fill);
    if (fill == QChar ('0') && width > 0) return "-" + pad (digits, width - 1, fill);
    return pad ("-" + digits, width, fill);
  }
  QString put (std::vector<std::string> const& with) const
  {
    // Every place: where it is, how long, its number.
    struct Place { size_t at, len; int n; };
    std::vector<Place> places;
    std::vector<int> ns;
    for (size_t i = 0; i + 1 < m_s.size (); ++i)
      {
        if (m_s[i] != '%' || !QChar (m_s[i + 1]).isDigit ()) continue;
        size_t len = 2;
        int n = m_s[i + 1] - '0';
        if (i + 2 < m_s.size () && QChar (m_s[i + 2]).isDigit ()) { n = 10 * n + m_s[i + 2] - '0'; len = 3; }
        if (n == 0) continue;
        places.push_back ({i, len, n});
        ns.push_back (n);
        i += len - 1;
      }
    std::sort (ns.begin (), ns.end ());
    ns.erase (std::unique (ns.begin (), ns.end ()), ns.end ());
    std::string o;
    size_t from = 0;
    for (auto const& p : places)
      {
        size_t const k = size_t (std::lower_bound (ns.begin (), ns.end (), p.n) - ns.begin ());
        if (k >= with.size ()) continue;
        o += m_s.substr (from, p.at - from) + with[k];
        from = p.at + p.len;
      }
    return own (o + m_s.substr (from));
  }
};

inline bool operator== (QChar a, char b) { return a == QChar (b); }

class QRegularExpression
{
public:
  class Match
  {
  public:
    explicit Match (bool m) : m_m (m) {}
    bool hasMatch () const { return m_m; }
  private:
    bool m_m;
  };
  QRegularExpression (QString const& p) : m_re (p.raw (), std::regex::ECMAScript | std::regex::optimize) {}
  Match match (QString const& s) const { return Match (std::regex_search (s.raw (), m_re)); }
  std::regex const& re () const { return m_re; }
private:
  std::regex m_re;
};

inline bool QString::contains (QRegularExpression const& re) const { return re.match (*this).hasMatch (); }

class QStringList : public QVector<QString>
{
public:
  using QVector<QString>::QVector;
  QStringList () = default;
  QStringList (QVector<QString> const& o) : QVector<QString> (o) {}
  QStringList mid (int i, int n = -1) const { return QStringList (QVector<QString>::mid (i, n)); }
  QString join (QString const& sep) const
  {
    QString o;
    for (int i = 0; i < size (); ++i) { if (i) o += sep; o += at (i); }
    return o;
  }
};

inline QStringList QString::split (QLatin1Char sep, Qt::SplitBehavior b) const
{
  QStringList o;
  size_t from = 0;
  for (;;)
    {
      size_t const p = m_s.find (sep.toLatin1 (), from);
      std::string const part = m_s.substr (from, p == std::string::npos ? std::string::npos : p - from);
      if (!part.empty () || b == Qt::KeepEmptyParts) o.push_back (own (part));
      if (p == std::string::npos) return o;
      from = p + 1;
    }
}

inline QStringList QString::split (QRegularExpression const& sep, Qt::SplitBehavior b) const
{
  QStringList o;
  for (std::sregex_token_iterator it (m_s.begin (), m_s.end (), sep.re (), -1), end; it != end; ++it)
    if (it->length () || b == Qt::KeepEmptyParts) o.push_back (own (it->str ()));
  return o;
}

#endif
