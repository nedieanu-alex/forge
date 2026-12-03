import type { Post } from './posts';

export function renderPostList(posts: Post[]): string {
  return posts.map((post) => `<li>${post.title}</li>`).join('');
}

export function renderPostTitle(post: Post): string {
  return `<h1>${post.title}</h1>`;
}
