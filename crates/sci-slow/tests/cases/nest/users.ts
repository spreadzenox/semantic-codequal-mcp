export class UsersService {
  async findUserById(id: string) {
    return this.prisma.user.findUnique({ where: { id } });
  }
  async findOrdersOfUser(id: string) {
    return this.prisma.order.findMany({ where: { userId: id } });
  }
  async renameUser(id: string, name: string) {
    return this.prisma.user.update({ where: { id }, data: { name } });
  }
}
