def qsort(xs):
    if len(xs) < 2:
        return xs
    p = xs[0]
    rest = xs[1:]
    return qsort([x for x in rest if x < p]) + [x for x in xs if x == p] + qsort([x for x in rest if x > p])


print(qsort([5, 3, 9, 1, 5, 2, 8]))
