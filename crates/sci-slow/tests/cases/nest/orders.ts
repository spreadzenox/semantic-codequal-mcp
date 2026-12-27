export class OrdersService {
  async yesRepository(orders: Order[]) {
    const out = [];
    for (const order of orders) {
      const user = await this.userRepository.findOne({ where: { id: order.userId } });
      out.push({ ...order, user });
    }
    return out;
  }
  async yesOtherFile(orders: Order[]) {
    const out = [];
    for (const order of orders) {
      const user = await this.users.findUserById(order.userId);
      out.push(user.name);
    }
    return out;
  }
  async noWrite(orders: Order[]) {
    for (const order of orders) {
      await this.users.renameUser(order.userId, order.name);
    }
  }
  async noSame(orders: Order[], id: string) {
    const out = [];
    for (const order of orders) {
      const user = await this.users.findUserById(id);
      out.push([user, order]);
    }
    return out;
  }
}
