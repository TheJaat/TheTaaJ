// cxxfs.cpp - checks of the three parts of C++'s library TheTaaJ J40
// added: <filesystem> on TheTaaJ's files, std::random_device on the
// kernel's entropy (arc4random), and wide characters (std::wstring,
// wide streams and <regex>, to_wstring).
//
//   with files cxxfs   every check, in a directory cxxfs.dir it makes
//                      and removes; "c++ files: N checks, all passed"
//
// Standard C++ only: the same file built for the host with its own
// library passes the same checks (the test is the checks' own check).

#include <algorithm>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <random>
#include <regex>
#include <set>
#include <sstream>
#include <string>
#include <system_error>
#include <vector>

namespace fs = std::filesystem;

static int checks;
static int failures;

static void check(bool ok, const char *what)
{
    checks++;
    if (!ok) {
        failures++;
        std::printf("cxxfs: FAILED: %s\n", what);
    }
}

static std::string contents(const fs::path &path)
{
    std::ifstream in(path, std::ios::binary);
    std::ostringstream out;
    out << in.rdbuf();
    return out.str();
}

static void files()
{
    const fs::path top = "cxxfs.dir";
    std::error_code error;
    fs::remove_all(top, error);

    // Paths, which are only text.
    fs::path p = "a/b/c.txt";
    check(p.filename() == "c.txt" && p.stem() == "c" && p.extension() == ".txt", "a path's parts");
    check(p.parent_path() == "a/b" && (fs::path("a") / "b" / "c.txt") == p, "a path built with /");
    check(fs::path("a/./b/../c").lexically_normal() == "a/c", "a path made normal");
    check(fs::path("/x/y/z").lexically_relative("/x") == "y/z", "a path relative to another");
    check(fs::current_path().is_absolute(), "the current directory is a whole path");

    // Directories and files.
    check(fs::create_directories(top / "a" / "b"), "directories made, several at once");
    check(fs::is_directory(top / "a" / "b") && fs::exists(top / "a"), "directories there");
    check(!fs::create_directory(top / "a"), "a directory there already is not made again");
    {
        std::ofstream out(top / "a" / "f.txt", std::ios::binary);
        out << "hello, filesystem\n";
    }
    check(fs::is_regular_file(top / "a" / "f.txt"), "a file written with ofstream is a file");
    check(fs::file_size(top / "a" / "f.txt") == 18, "its size");
    check(contents(top / "a" / "f.txt") == "hello, filesystem\n", "its contents read back with ifstream");
    check(fs::copy_file(top / "a" / "f.txt", top / "a" / "b" / "g.txt"), "a file copied");
    check(contents(top / "a" / "b" / "g.txt") == "hello, filesystem\n", "the copy's contents");
    fs::rename(top / "a" / "b" / "g.txt", top / "a" / "b" / "h.txt");
    check(!fs::exists(top / "a" / "b" / "g.txt") && fs::exists(top / "a" / "b" / "h.txt"), "a file renamed");
    fs::resize_file(top / "a" / "b" / "h.txt", 5);
    check(contents(top / "a" / "b" / "h.txt") == "hello", "a file made shorter");
    auto when = fs::last_write_time(top / "a" / "f.txt", error);
    check(!error && when.time_since_epoch().count() != 0, "a file's last write time");

    // What is in a directory.
    std::set<std::string> names;
    for (const auto &entry : fs::directory_iterator(top / "a"))
        names.insert(entry.path().filename().string());
    check(names == std::set<std::string>{"b", "f.txt"}, "directory_iterator: what is in a directory");
    int everything = 0, regular = 0;
    for (const auto &entry : fs::recursive_directory_iterator(top)) {
        everything++;
        regular += entry.is_regular_file();
    }
    check(everything == 4 && regular == 2, "recursive_directory_iterator: all that is under it");

    // Failures, as codes and as exceptions.
    (void)fs::file_size(top / "missing", error);
    check(error == std::errc::no_such_file_or_directory, "a missing file's size: no such file, as a code");
    bool thrown = false;
    try {
        (void)fs::file_size(top / "missing");
    } catch (const fs::filesystem_error &e) {
        thrown = e.code() == std::errc::no_such_file_or_directory && e.path1() == top / "missing";
    }
    check(thrown, "a missing file's size: filesystem_error, with its path");
    check(!fs::remove(top / "missing"), "removing what is not there says so");

    check(fs::remove_all(top) == 5, "remove_all: everything, counted");
    check(!fs::exists(top), "and it is gone");
}

static void randomness()
{
    std::random_device device;
    // Four values of 32 bits all the same would be a broken source.
    unsigned first = device();
    bool differ = false;
    for (int i = 0; i < 3; i++)
        differ |= device() != first;
    check(differ, "random_device gives different numbers");
    std::uniform_int_distribution<int> die(1, 6);
    bool in_range = true;
    std::set<int> seen;
    for (int i = 0; i < 600; i++) {
        int n = die(device);
        in_range &= n >= 1 && n <= 6;
        seen.insert(n);
    }
    check(in_range && seen.size() == 6, "a die thrown 600 times with it: every face, none other");
    std::mt19937 engine(device());
    check(engine() != engine(), "a generator seeded from it");
}

static void wide()
{
    std::wstring w = L"wide ";
    w += L"text";
    check(w.size() == 9 && w.find(L"text") == 5, "std::wstring");
    std::wostringstream out;
    out << 42 << L' ' << 2.5 << L" wide";
    check(out.str() == L"42 2.5 wide", "a wide string stream, written");
    std::wistringstream in(L"17 3.25 word");
    int i = 0;
    double d = 0;
    std::wstring word;
    in >> i >> d >> word;
    check(i == 17 && d == 3.25 && word == L"word", "a wide string stream, read");
    check(std::to_wstring(1234) == L"1234" && std::to_wstring(-7) == L"-7", "to_wstring of integers");
    check(std::stoi(std::wstring(L"  -56")) == -56 && std::stod(std::wstring(L"1.5")) == 1.5, "stoi and stod of wide text");
    std::wregex pattern(L"(a+)(b*)c");
    std::wsmatch match;
    std::wstring subject = L"xxaaabbc";
    check(std::regex_search(subject, match, pattern) && match[1] == L"aaa" && match[2] == L"bb", "a wide regex");
    std::wstring sorted = L"dcba";
    std::sort(sorted.begin(), sorted.end());
    check(sorted == L"abcd", "wide characters in order");
    // A wide file stream: wide characters out, their bytes in the file.
    // (Not std::wcout: a stream used wide cannot also be used narrow, and
    // the checks' lines are printed narrow.)
    {
        std::wofstream file("cxxfs.wide");
        file << L"wide out " << 7 << L'\n';
    }
    check(contents("cxxfs.wide") == "wide out 7\n", "a wide file stream's bytes");
    std::wifstream back("cxxfs.wide");
    std::wstring line;
    std::getline(back, line);
    check(line == L"wide out 7", "and read back wide");
    back.close();
    fs::remove("cxxfs.wide");
}

int main()
{
    files();
    randomness();
    wide();
    if (failures) {
        std::printf("c++ files: %d of %d checks failed\n", failures, checks);
        return 1;
    }
    std::printf("c++ files: %d checks, all passed\n", checks);
    return 0;
}
