#include <algorithm>
#include <cstring>
#include <string>
#include <vector>

int yes_strlen(const char *text) {
    int n = 0;
    for (size_t i = 0; i < strlen(text); i++) {
        if (text[i] == ' ') n++;
    }
    return n;
}

int yes_find(const std::vector<std::string> &rows, const std::vector<std::string> &known_ids) {
    int n = 0;
    for (const auto &row : rows) {
        if (std::find(known_ids.begin(), known_ids.end(), row) != known_ids.end()) {
            n++;
        }
    }
    return n;
}

// The text changes while it is measured.
int no_strlen(char *text) {
    int n = 0;
    for (size_t i = 0; i < strlen(text); i++) {
        text[i] = 'x';
        n++;
    }
    return n;
}

void job(std::istream &in) {
    std::vector<std::string> rows;
    std::string line;
    while (std::getline(in, line)) {
        rows.push_back(line);
    }
    yes_find(rows, rows);
}
