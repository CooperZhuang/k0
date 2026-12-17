def twice(f):
    return lambda x: f(f(x))


def compose(f, g):
    return lambda x: f(g(x))


print(compose(lambda x: x + 1, twice(lambda x: x * 2))(3))
