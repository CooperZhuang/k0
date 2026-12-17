def total(n):
    acc = 0
    while n > 0:
        acc += n
        n -= 1
    return acc


print(total(1000000))
