import { posts } from './posts';

export function findPostBySlug(slug: string) {
  return posts.find((post) => post.slug === slug);
}
