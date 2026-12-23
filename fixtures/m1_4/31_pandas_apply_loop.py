import pandas as pd

def applied(df: pd.DataFrame, n):
    t = 0
    for i in range(n):
        r = df.apply(lambda row: row, axis=1)
        t += 1
    return t
