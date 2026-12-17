import sys

text = sys.stdin.read()
lines = [x for x in text.split("\n") if len(x) > 0]


def words(line):
    return len([w for w in line.split(" ") if len(w) > 0])


print(len(lines))
print(sum(words(x) for x in lines))
