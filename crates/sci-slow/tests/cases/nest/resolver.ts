@Resolver(() => Order)
export class OrderResolver {
  @ResolveField(() => User)
  async yesOthers(@Parent() order: Order) {
    return this.users.findOrdersOfUser(order.userId);
  }
  // Prisma groups these by itself.
  @ResolveField(() => User)
  async noUser(@Parent() order: Order) {
    return this.users.findUserById(order.userId);
  }
  // The others get nothing, without a query.
  @ResolveField(() => User)
  async noOther(@Parent() order: Order, @GqlUser() user: User) {
    if (user.id !== order.userId) return null;
    return this.users.findOrdersOfUser(order.userId);
  }
  @ResolveField(() => User)
  async noLoader(@Parent() order: Order) {
    return this.userLoader.load(order.userId);
  }
  @Query(() => User)
  async noQuery(@Args("id") id: string) {
    return this.users.findUserById(id);
  }
}
