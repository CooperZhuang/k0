def prime(n):
    return n > 1 and [d for d in range(2, n) if n % d == 0] == []


print(list(filter(prime, range(2, 30))))
