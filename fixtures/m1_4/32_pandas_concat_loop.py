import pandas as pd

def grow(df: pd.DataFrame, n):
    acc = df
    for i in range(n):
        acc = pd.concat([acc, df])
    return acc
