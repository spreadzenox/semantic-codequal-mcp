import pandas as pd

def rows(df: pd.DataFrame, n):
    t = 0
    for i in range(n):
        for idx, row in df.iterrows():
            t += 1
    return t
