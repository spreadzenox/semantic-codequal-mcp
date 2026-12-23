async def consume(client):
    item = await client.fetch()
    async with client as handle:
        return await handle.send(item)
