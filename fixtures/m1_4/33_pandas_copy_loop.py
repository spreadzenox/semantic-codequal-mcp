import pandas as pd

def copy_df(df: pd.DataFrame, n):
    for i in range(n):
        local = df.copy()
    return local
