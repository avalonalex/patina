;;; What a program writes.  All of it stands for ordinary Scheme, or for nothing.
(define-syntax : (syntax-rules () ((_ name type) (begin))))
(define-syntax define-type              ; the name is defined, so that a library can export it, but it has no use
  (syntax-rules () ((_ (name parameter ...) type) (define-type name)) ((_ name type) (define-type name)) ((_ (name parameter ...)) (define-type name))
                   ((_ name) (define-syntax name (syntax-rules () ((_ "this is a type") #f))))))
(define-syntax believe (syntax-rules () ((_ name type) (begin))))
(define-syntax ann (syntax-rules () ((_ e type) e)))
(define-syntax trust (syntax-rules () ((_ e type) e)))
(define (assert ok) (if (not ok) (error "assertion failed")))
