export interface SessionUser {
  id: string;
  name: string;
}

export function isAuthenticated(user: SessionUser | null): boolean {
  return user !== null && user.id.length > 0;
}
