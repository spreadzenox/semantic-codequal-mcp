global_name = 10

class Box:
    global_name = 20

    def method(self, key):
        return self.data[key], global_name

    async def read(self):
        return await self.method("k")
