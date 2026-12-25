;; SRFI 146 mappings: what `mapping-catenate` and the cuts put together must be
;; as good a mapping as one that was filled key by key (#1291).
;;
;; The bundled reference implementation keeps the keys in a red-black tree. Its
;; `mapping-catenate` took any two trees for equally high and put them under a
;; new root, so a mapping made of joins became as deep as a list, and finding a
;; key took as many steps as there were keys. Deletion went wrong as well, for
;; it trusts the rules of such trees: in a mapping of two keys that had been
;; joined or cut, `mapping-delete` raised an error, or answered a mapping that
;; could not be read. `mapping-split` and the `mapping-range` procedures put
;; their answers together with the same procedure. The repair is the three
;; PATINA LOCAL EDITs in `lib/nieper/rbtree.scm`.
;;
;; Upstream's own suite, which runs in `upstream_srfi_suites.rs`, passed all
;; along: it joins mappings once, and reads what it joined or cut, but never
;; deletes from it.
;;
;; SRFI 146 states no cost. The rows about it hold a mapping to what a
;; red-black tree gives, and need no clock: they count the questions that a
;; lookup asks the comparator.

(import (scheme base) (scheme inexact) (srfi 128) (srfi 146) (srfi 64))
;; The tree itself, for the last section. Only Patina has it as a library; chibi
;; warns about the `rb:` names while compiling, and never evaluates them.
(cond-expand
  (patina (import (prefix (nieper rbtree) rb:)))
  (else))

(test-begin "mappings")

(define questions 0)
(define (counted compare)
  (lambda (a b) (set! questions (+ questions 1)) (compare a b)))
(define cmp (make-comparator exact-integer? (counted =) (counted <) #f))

;; The whole numbers from FROM up to TO, without TO.
(define (numbers from to)
  (if (< from to) (cons from (numbers (+ from 1) to)) '()))
;; Every mapping below gives each key its tenfold.
(define (entries from to)
  (map (lambda (k) (cons k (* 10 k))) (numbers from to)))

(define empty (mapping cmp))
(define (join m1 k m2) (mapping-catenate cmp m1 k (* 10 k) m2))
(define (filled from to)
  (let loop ((k from) (m empty))
    (if (= k to) m (loop (+ k 1) (mapping-set m k (* 10 k))))))
(define (joined-on-the-right from to)
  (let loop ((k from) (m empty))
    (if (= k to) m (loop (+ k 1) (join m k empty)))))
(define (joined-on-the-left from to)
  (let loop ((k (- to 1)) (m empty))
    (if (< k from) m (loop (- k 1) (join empty k m)))))

;; A red-black tree of n keys has at most 2 log2(n+1) levels, and a lookup asks
;; at most two questions at each, one for = and one for <. The answer is the
;; first key of M that takes more, with the number of questions it took, or #f
;; if there is none.
(define (slow-lookup m)
  (define limit (* 4 (log (+ (mapping-size m) 1) 2)))
  (let loop ((keys (mapping-keys m)))
    (if (null? keys)
        #f
        (begin
          (set! questions 0)
          (mapping-ref m (car keys))
          (if (> questions limit)
              (list (car keys) questions)
              (loop (cdr keys)))))))

;; ─── Joins ───────────────────────────────────────────────────────────────────

(define right (joined-on-the-right 0 300))
(define left (joined-on-the-left 0 300))

(test-equal "mappings joined key by key hold every association in order"
  (list (entries 0 300) (entries 0 300))
  (list (mapping->alist right) (mapping->alist left)))
(test-equal "a lookup is short after joins on the right" #f (slow-lookup right))
(test-equal "a lookup is short after joins on the left" #f (slow-lookup left))

;; Blocks of 0 to 19 keys, each size once on the right and once on the left of
;; what is there, so that either side of a join is the higher one. That makes
;; 190 keys and 20 pivots on each side of 1000.
(define blocks
  (let loop ((size 0) (from 1000) (to 1000) (m empty))
    (if (= size 20)
        m
        (let ((start (- from 1 size)) (end (+ to 1 size)))
          (loop (+ size 1) start end
                (join (filled start (- from 1))
                      (- from 1)
                      (join m to (filled (+ to 1) end))))))))

(test-equal "blocks joined on both sides hold every association in order"
  (entries 790 1210)
  (mapping->alist blocks))
(test-equal "a lookup is short after joins of blocks" #f (slow-lookup blocks))

(define large-and-small
  (list (join right 300 (joined-on-the-left 301 340))
        (join (joined-on-the-right -40 -1) -1 left)))

(test-equal "a large and a small mapping joined hold every association in order"
  (list (entries 0 340) (entries -40 300))
  (map mapping->alist large-and-small))
(test-equal "a lookup is short after a join of a large and a small mapping"
  '(#f #f)
  (map slow-lookup large-and-small))

;; ─── Cuts ────────────────────────────────────────────────────────────────────

(define (parts m k) (call-with-values (lambda () (mapping-split m k)) list))
(define (ranges m k)
  (list (mapping-range< m k) (mapping-range<= m k) (mapping-range= m k)
        (mapping-range>= m k) (mapping-range> m k)))
(define what-170-cuts
  (list (entries 0 170) (entries 0 171) (entries 170 171)
        (entries 170 300) (entries 171 300)))

(test-equal "the parts of a mapping of joins hold what they must"
  (list what-170-cuts what-170-cuts)
  (list (map mapping->alist (parts right 170))
        (map mapping->alist (ranges left 170))))
(test-equal "a lookup in the parts of a mapping of joins is short"
  '((#f #f #f #f #f) (#f #f #f #f #f))
  (list (map slow-lookup (parts right 170))
        (map slow-lookup (ranges left 170))))

;; Cut at a key, and joined around it again, fifty times over.
(define recut
  (let loop ((i 0) (m (filled 0 100)))
    (if (= i 50)
        m
        (let* ((k (modulo (* i 37) 100)) (ps (parts m k)))
          (loop (+ i 1) (join (car ps) k (list-ref ps 4)))))))

(test-equal "a mapping cut and joined again holds every association in order"
  (entries 0 100)
  (mapping->alist recut))
(test-equal "a lookup is short after cuts and joins in turn" #f
  (slow-lookup recut))

;; ─── Deletion from what was joined or cut ────────────────────────────────────

;; The first key of M whose deletion does not leave exactly the other keys, or
;; #f if there is none.
(define (wrong-deletion m)
  (define keys (mapping-keys m))
  (define (without k)
    (let loop ((ks keys))
      (if (= (car ks) k) (cdr ks) (cons (car ks) (loop (cdr ks))))))
  (let loop ((ks keys))
    (cond ((null? ks) #f)
          ((equal? (mapping-keys (mapping-delete m (car ks)))
                   (without (car ks)))
           (loop (cdr ks)))
          (else (car ks)))))

(test-equal "either of two keys that were joined can be deleted"
  '(#f #f)
  (map wrong-deletion
       (list (joined-on-the-right 0 2) (joined-on-the-left 0 2))))
(test-equal "either of two keys that were cut out can be deleted"
  '(#f #f)
  (map wrong-deletion
       (list (mapping-range< (filled 0 4) 2) (mapping-range> (filled 0 4) 1))))
(test-equal "every key of a mapping of joins can be deleted"
  '(#f #f)
  (map wrong-deletion
       (list (joined-on-the-right 0 40) (joined-on-the-left 0 40))))

(define (delete-mixed m from to)
  (apply mapping-delete m
         (map (lambda (i) (modulo (* i 37) 100)) (numbers from to))))
(test-equal "all keys of a mapping of joins can be deleted, one after the other"
  '(50 #f ())
  (let ((half (delete-mixed (joined-on-the-right 0 100) 0 50)))
    (list (mapping-size half)
          (slow-lookup half)
          (mapping->alist (delete-mixed half 50 100)))))

;; ─── The rules of red-black trees ────────────────────────────────────────────

;; For Patina alone, which has the tree as a library of its own. A node is a
;; vector #(colour left #(key value) right), and a leaf #(black #f #f #f).

;; The number of black nodes on each path down from TREE, or #f if TREE breaks a
;; rule: the paths have the same number, and a red node has no red child. There
;; is no third colour either; a deletion makes white nodes, and must not leave
;; one.
(define (black-height tree)
  (define (black? tree) (eq? (vector-ref tree 0) 'black))
  (define left (vector-ref tree 1))
  (define right (vector-ref tree 3))
  (if (vector-ref tree 2)
      (let ((l (black-height left)) (r (black-height right)))
        (and l r (= l r)
             (case (vector-ref tree 0)
               ((black) (+ l 1))
               ((red) (and (black? left) (black? right) l))
               (else #f))))
      (and (black? tree) 0)))
(define (tree-keys tree)
  (let loop ((tree tree) (keys '()))
    (if (vector-ref tree 2)
        (loop (vector-ref tree 1)
              (cons (vector-ref (vector-ref tree 2) 0)
                    (loop (vector-ref tree 3) keys)))
        keys)))
(define (red-black-tree? tree keys)
  (and (eq? (vector-ref tree 0) 'black)
       (black-height tree)
       (equal? (tree-keys tree) keys)))

(define (tree-of keys)
  (let loop ((tree (rb:make-tree)) (keys keys))
    (if (null? keys)
        tree
        (let-values (((tree obj)
                      (rb:tree-search
                       cmp tree (car keys)
                       (lambda (insert ignore) (insert (car keys) 'value #f))
                       (lambda (key value update remove) (error "twice" key)))))
          (loop tree (cdr keys))))))

;; The pairs of sizes, up to MOST keys, for which the join is not such a tree.
;; The left trees are filled in rising order and the right ones in falling
;; order, which puts red nodes on the two sides that a join can walk down.
(define (wrong-joins most)
  (define sizes (numbers 0 (+ most 1)))
  (define lefts (map (lambda (n) (tree-of (numbers 0 n))) sizes))
  (define rights
    (map (lambda (n) (tree-of (reverse (numbers 101 (+ 101 n))))) sizes))
  (define wrong '())
  (for-each
   (lambda (m left)
     (for-each
      (lambda (n right)
        (if (not (red-black-tree?
                  (rb:tree-catenate left 100 'value right)
                  (append (numbers 0 m) (numbers 100 (+ 101 n)))))
            (set! wrong (cons (list m n) wrong))))
      sizes rights))
   sizes lefts)
  (reverse wrong))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "every join of trees of 0 to 30 keys is a red-black tree" '()
  (wrong-joins 30))

;; The places at which a cut of a tree of N keys leaves a part that is not such
;; a tree. The keys are the even numbers, so half of the places are between two.
(define (wrong-cuts n)
  (define keys (map (lambda (i) (* 2 i)) (numbers 0 n)))
  (define tree (tree-of keys))
  (define (those in?) ; the keys that are IN?
    (let loop ((ks keys))
      (cond ((null? ks) '())
            ((in? (car ks)) (cons (car ks) (loop (cdr ks))))
            (else (loop (cdr ks))))))
  (define (cut-right? place)
    (let-values (((below up-to at from above) (rb:tree-split cmp tree place)))
      (and (red-black-tree? below (those (lambda (k) (< k place))))
           (red-black-tree? up-to (those (lambda (k) (<= k place))))
           (red-black-tree? at (those (lambda (k) (= k place))))
           (red-black-tree? from (those (lambda (k) (>= k place))))
           (red-black-tree? above (those (lambda (k) (> k place)))))))
  (let loop ((places (numbers -1 (* 2 n))))
    (cond ((null? places) '())
          ((cut-right? (car places)) (loop (cdr places)))
          (else (cons (car places) (loop (cdr places)))))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "every cut of a tree of 30 keys makes red-black trees" '()
  (wrong-cuts 30))

(test-end "mappings")
